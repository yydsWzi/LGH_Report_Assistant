#![cfg_attr(not(test), windows_subsystem = "windows")]
mod chart;
mod desktop;
#[cfg(feature = "ui-test")]
mod smoke;
mod trend;
mod ui;
fn main() -> Result<(), slint::PlatformError> {
    desktop::run()
}
use rusqlite::{params, Connection};
use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{Read, Write};

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};
use std::time::{SystemTime, UNIX_EPOCH};

const NEW_BLOCK: usize = 704;
const OLD_BLOCK: usize = 512;
const NEW_HEADER: u64 = 8 * NEW_BLOCK as u64;
const CHUNK_BLOCKS: usize = 4096;

#[derive(Clone)]
struct Tag {
    name: String,
    comment: String,
    logged: bool,
    event_logged: bool,
    kind: String,
}

#[derive(Clone, Default)]
struct TagStats {
    records: u64,
    first: Option<u64>,
    last: Option<u64>,
}

#[derive(Clone)]
struct ScanStatus {
    running: bool,
    finished: bool,
    error: String,
    path: String,
    format: String,
    bytes_done: u64,
    bytes_total: u64,
    tags_with_data: usize,
    stats: HashMap<String, TagStats>,
}

#[derive(Clone, Default)]
struct ReportStatus {
    running: bool,
    phase: String,
    message: String,
    bytes_done: u64,
    bytes_total: u64,
    records: u64,
    estimated_bytes: u64,
    estimated_export_rows: u64,
    estimated_export_bytes: u64,
    dataset_path: String,
}

#[derive(Clone)]
struct ReportRequest {
    start: u64,
    end: u64,
    interval_secs: u64,
    tags: Vec<String>,
    files: Vec<PathBuf>,
    dataset_dir: PathBuf,
}

#[derive(Clone, Copy)]
struct SampleRun {
    tag_id: i64,
    start_ts: u64,
    last_ts: u64,
    step_ticks: u64,
    count: u64,
    value_bits: u64,
}

fn write_sample_run(insert: &mut rusqlite::Statement<'_>, run: SampleRun) -> Result<(), String> {
    insert
        .execute(params![
            run.tag_id,
            run.start_ts as i64,
            run.step_ticks as i64,
            run.count as i64,
            f64::from_bits(run.value_bits)
        ])
        .map_err(|e| format!("写入压缩历史片段失败: {e}"))?;
    Ok(())
}

impl Default for ScanStatus {
    fn default() -> Self {
        Self {
            running: false,
            finished: false,
            error: String::new(),
            path: String::new(),
            format: String::new(),
            bytes_done: 0,
            bytes_total: 0,
            tags_with_data: 0,
            stats: HashMap::new(),
        }
    }
}

#[derive(Default)]
struct AppState {
    tags: Vec<Tag>,
    scan: ScanStatus,
    report: ReportStatus,
}

fn app_data_dir() -> PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("LGH_Report_Assistant")
}

fn load_config() -> (String, String, String, String) {
    let path = app_data_dir().join("config.toml");
    let Ok(text) = fs::read_to_string(path) else {
        return (
            String::new(),
            String::new(),
            String::new(),
            app_data_dir().join("datasets").display().to_string(),
        );
    };
    let mut project = String::new();
    let mut history = String::new();
    let mut runtime_point_file = String::new();
    let mut dataset_dir = app_data_dir().join("datasets").display().to_string();
    for line in text.trim_start_matches('\u{feff}').lines() {
        if let Some((key, value)) = line.split_once('=') {
            let value = value.trim().trim_matches('"').replace("\\\\", "\\");
            match key.trim() {
                "project_directory" => project = value,
                "history_directory" => history = value,
                "runtime_point_file" => runtime_point_file = value,
                "dataset_directory" => dataset_dir = value,
                _ => {}
            }
        }
    }
    (project, history, runtime_point_file, dataset_dir)
}

fn save_config(
    project: &str,
    history: &str,
    runtime_point_file: &str,
    dataset_dir: &str,
) -> std::io::Result<()> {
    let dir = app_data_dir();
    fs::create_dir_all(&dir)?;
    let escape = |s: &str| s.replace('\\', "\\\\").replace('"', "\\\"");
    let text = format!(
        "project_directory = \"{}\"\nhistory_directory = \"{}\"\nruntime_point_file = \"{}\"\ndataset_directory = \"{}\"\n",
        escape(project),
        escape(history),
        escape(runtime_point_file),
        escape(dataset_dir)
    );
    fs::write(dir.join("config.toml"), text)
}

fn read_stable_copy(source: &Path, temp_name: &str) -> Result<PathBuf, String> {
    let before =
        fs::metadata(source).map_err(|e| format!("无法读取字典文件 {}: {e}", source.display()))?;
    let size = before.len();
    let modified = before.modified().ok();
    let temp_dir = std::env::temp_dir().join("LGH_Report_Assistant");
    fs::create_dir_all(&temp_dir).map_err(|e| format!("无法创建临时目录: {e}"))?;
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let target = temp_dir.join(format!("{temp_name}_{}_{}.copy", std::process::id(), nonce));
    fs::copy(source, &target).map_err(|e| format!("复制字典到临时目录失败: {e}"))?;
    let after = fs::metadata(source).map_err(|e| format!("复制后无法检查源文件: {e}"))?;
    if size != after.len() || modified != after.modified().ok() {
        let _ = fs::remove_file(&target);
        return Err(format!(
            "字典文件复制期间发生变化，请稍后重试: {}",
            source.display()
        ));
    }
    if fs::metadata(&target).map(|m| m.len()).unwrap_or(0) != size {
        let _ = fs::remove_file(&target);
        return Err("临时副本大小校验失败".to_string());
    }
    Ok(target)
}

fn decode_comment(bytes: &[u8]) -> String {
    let bytes = bytes.split(|b| *b == 0).next().unwrap_or_default();
    if bytes.is_empty() {
        return String::new();
    }
    #[cfg(windows)]
    unsafe {
        use std::ffi::c_int;
        #[link(name = "Kernel32")]
        extern "system" {
            fn MultiByteToWideChar(
                code_page: u32,
                flags: u32,
                input: *const u8,
                input_len: c_int,
                output: *mut u16,
                output_len: c_int,
            ) -> c_int;
        }
        let count = MultiByteToWideChar(
            936,
            0,
            bytes.as_ptr(),
            bytes.len() as c_int,
            std::ptr::null_mut(),
            0,
        );
        if count > 0 {
            let mut wide = vec![0u16; count as usize];
            let written = MultiByteToWideChar(
                936,
                0,
                bytes.as_ptr(),
                bytes.len() as c_int,
                wide.as_mut_ptr(),
                count,
            );
            if written > 0 {
                return String::from_utf16_lossy(&wide[..written as usize])
                    .trim()
                    .to_string();
            }
        }
    }
    String::from_utf8_lossy(bytes).trim().to_string()
}

fn tag_kind(code: u16) -> &'static str {
    match code {
        201 | 202 => "离散",
        203 | 204 => "整数",
        205 | 206 => "实数",
        208 => "I/O消息",
        209 => "内存离散",
        211 => "内存整数",
        213 => "内存实数",
        215 => "内存消息",
        _ => "其他",
    }
}

fn load_dictionary(project_dir: &str) -> Result<(Vec<Tag>, String), String> {
    let root = Path::new(project_dir);
    let source = if root.is_file() {
        root.to_path_buf()
    } else if root.join("tagname.x").is_file() {
        root.join("tagname.x")
    } else {
        root.join("tag").join("tagname.x")
    };
    if !source.is_file() {
        return Err(format!("找不到 InTouch 标签字典: {}", source.display()));
    }
    let copy = read_stable_copy(&source, "tagname")?;
    let extended_source = source.parent().unwrap_or(root).join("tag_ext.x");
    let extended_copy = if extended_source.is_file() {
        match read_stable_copy(&extended_source, "tag_ext") {
            Ok(path) => Some(path),
            Err(error) => {
                let _ = fs::remove_file(&copy);
                return Err(error);
            }
        }
    } else {
        None
    };
    let result = (|| {
        let mut file = File::open(&copy).map_err(|e| format!("打开标签字典副本失败: {e}"))?;
        let mut record = [0u8; 1024];
        let mut tags: HashMap<String, Tag> = HashMap::new();
        let mut record_count = 0usize;
        let mut invalid = 0usize;
        loop {
            let mut filled = 0usize;
            while filled < record.len() {
                let n = file
                    .read(&mut record[filled..])
                    .map_err(|e| format!("读取标签字典失败: {e}"))?;
                if n == 0 {
                    break;
                }
                filled += n;
            }
            if filled == 0 {
                break;
            }
            if filled != record.len() {
                invalid += 1;
                break;
            }
            record_count += 1;
            let name_bytes = record[..40].split(|b| *b == 0).next().unwrap_or_default();
            if name_bytes.is_empty() {
                continue;
            }
            let Ok(name) = std::str::from_utf8(name_bytes) else {
                invalid += 1;
                continue;
            };
            if !name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_$.:".contains(&b))
            {
                invalid += 1;
                continue;
            }
            let code = u16::from_le_bytes([record[0x122], record[0x123]]);
            let flags = u16::from_le_bytes([record[0x2c8], record[0x2c9]]);
            let tag = Tag {
                name: name.to_string(),
                comment: decode_comment(&record[0x81..0x100]),
                logged: flags & 0x01 != 0,
                event_logged: flags & 0x04 != 0,
                kind: tag_kind(code).to_string(),
            };
            tags.entry(tag.name.clone()).or_insert(tag);
        }
        let mut values: Vec<Tag> = tags.into_values().collect();
        values.sort_by(|a, b| {
            a.name
                .to_ascii_lowercase()
                .cmp(&b.name.to_ascii_lowercase())
        });
        let message = format!(
            "读取 {} 条固定长度记录，识别 {} 个唯一标签，跳过 {} 个空白或非标签记录。",
            record_count,
            values.len(),
            invalid
        );
        Ok((values, message))
    })();
    let _ = fs::remove_file(copy);
    if let Some(path) = extended_copy {
        let _ = fs::remove_file(path);
    }
    result
}

fn detect_lgh(path: &Path) -> Result<(usize, u64, String), String> {
    let mut file = open_lgh_readonly(path)?;
    let _ = file
        .metadata()
        .map_err(|e| format!("无法读取 LGH 文件属性: {e}"))?;
    let mut prefix = vec![0u8; NEW_HEADER as usize + 2];
    let got = file
        .read(&mut prefix)
        .map_err(|e| format!("读取 LGH 文件头失败: {e}"))?;
    let new_magic =
        got >= prefix.len() && prefix[NEW_HEADER as usize..NEW_HEADER as usize + 2] == [0xbc, 0x1b];
    let old_magic = got >= OLD_BLOCK + 2 && prefix[OLD_BLOCK..OLD_BLOCK + 2] == [0xec, 0x13];
    if new_magic {
        Ok((
            NEW_BLOCK,
            NEW_HEADER,
            "InTouch 2023 R2 / 704 字节块".to_string(),
        ))
    } else if old_magic {
        Ok((OLD_BLOCK, 0, "旧版 / 512 字节块".to_string()))
    } else {
        Err(
            "无法识别 LGH 格式头。文件可能不是受支持的 InTouch LGH，或属于尚未验证的格式版本。"
                .to_string(),
        )
    }
}

fn open_lgh_readonly(path: &Path) -> Result<File, String> {
    let metadata = fs::metadata(path)
        .map_err(|e| format!("无法访问路径 {}: {}", path.display(), explain_io_error(&e)))?;
    if !metadata.is_file() {
        return Err(format!("指定路径不是 LGH 文件，而是目录或其他文件类型: {}。请使用“最新文件”选择目录中的具体文件。", path.display()));
    }
    File::open(path).map_err(|e| {
        format!(
            "无法读取 LGH 文件 {}: {}",
            path.display(),
            explain_io_error(&e)
        )
    })
}

fn explain_io_error(error: &std::io::Error) -> String {
    if error.kind() == std::io::ErrorKind::PermissionDenied {
        format!("Windows 拒绝访问（{}）。请确认当前账户对文件有读取权限，路径指向具体 .lgh 文件，并检查历史记录服务是否以独立账户或受限权限运行。", error)
    } else {
        error.to_string()
    }
}

fn latest_lgh_file(directory: &str) -> Result<PathBuf, String> {
    let root = Path::new(directory);
    let entries = fs::read_dir(root).map_err(|e| {
        format!(
            "无法读取历史目录 {}: {}",
            root.display(),
            explain_io_error(&e)
        )
    })?;
    let mut files = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|e| format!("读取历史目录条目失败: {}", explain_io_error(&e)))?;
        let path = entry.path();
        if path.is_file()
            && path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("lgh"))
        {
            files.push(path);
        }
    }
    files.sort_by(|a, b| a.file_name().cmp(&b.file_name()));
    files
        .pop()
        .ok_or_else(|| format!("历史目录中没有找到 .lgh 文件: {}", root.display()))
}

fn filetime_local(filetime: u64) -> String {
    let seconds_since_1601 = (filetime / 10_000_000) as i64;
    let unix = seconds_since_1601 - 11_644_473_600 + 8 * 3600;
    let days = unix.div_euclid(86_400);
    let second_of_day = unix.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02}:{:02}",
        second_of_day / 3600,
        second_of_day / 60 % 60,
        second_of_day % 60
    )
}

fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let mut y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = mp + if mp < 10 { 3 } else { -9 };
    y += if m <= 2 { 1 } else { 0 };
    (y, m, d)
}

fn read_u32(data: &[u8], pos: usize) -> u32 {
    u32::from_le_bytes(data[pos..pos + 4].try_into().unwrap())
}
fn read_u64(data: &[u8], pos: usize) -> u64 {
    u64::from_le_bytes(data[pos..pos + 8].try_into().unwrap())
}

fn scan_lgh(path: &str, selected: &[String], state: Arc<Mutex<AppState>>) -> Result<(), String> {
    let path_ref = Path::new(path);
    let (block_size, start, format) = detect_lgh(path_ref)?;
    let file_size = fs::metadata(path_ref).map_err(|e| e.to_string())?.len();
    let selected_set: HashSet<&str> = selected.iter().map(String::as_str).collect();
    let mut stats: HashMap<String, TagStats> = HashMap::new();
    let mut file = open_lgh_readonly(path_ref)?;
    use std::io::{Seek, SeekFrom};
    file.seek(SeekFrom::Start(start))
        .map_err(|e| e.to_string())?;
    let chunk_size = block_size * CHUNK_BLOCKS;
    let mut chunk = vec![0u8; chunk_size];
    let mut bytes_done = start;
    let mut last_update = Instant::now();
    loop {
        let got = file
            .read(&mut chunk)
            .map_err(|e| format!("读取 LGH 数据失败: {e}"))?;
        if got < block_size {
            break;
        }
        let aligned = got / block_size * block_size;
        for block in chunk[..aligned].chunks_exact(block_size) {
            let (name_offset, count_offset, record_offset, maximum, op_ok) =
                if block_size == NEW_BLOCK {
                    let typ = read_u32(block, 0);
                    (
                        16,
                        4,
                        248,
                        28,
                        matches!(typ, 0x0001_1bbc | 0x0002_1bbc | 0x0003_1bbc),
                    )
                } else {
                    let op = &block[..4];
                    (
                        16,
                        4,
                        56,
                        28,
                        matches!(
                            op,
                            [0xec, 0x13, 0x01, 0x00]
                                | [0xec, 0x13, 0x02, 0x00]
                                | [0xec, 0x13, 0x03, 0x00]
                        ),
                    )
                };
            if !op_ok {
                continue;
            }
            let raw_name = &block[name_offset..name_offset + 40];
            let raw_name = raw_name.split(|b| *b == 0).next().unwrap_or_default();
            let Ok(name) = std::str::from_utf8(raw_name) else {
                continue;
            };
            if !selected_set.contains(name) {
                continue;
            }
            let count = (read_u32(block, count_offset) as usize).min(maximum);
            if count == 0 {
                continue;
            }
            let entry = stats.entry(name.to_string()).or_default();
            for i in 0..count {
                let pos = record_offset + i * 16;
                if pos + 16 > block_size {
                    break;
                }
                let timestamp = read_u64(block, pos);
                entry.records += 1;
                entry.first = Some(entry.first.map_or(timestamp, |v| v.min(timestamp)));
                entry.last = Some(entry.last.map_or(timestamp, |v| v.max(timestamp)));
            }
        }
        bytes_done += aligned as u64;
        if last_update.elapsed() >= Duration::from_millis(500) {
            if let Ok(mut current) = state.lock() {
                current.scan.bytes_done = bytes_done.min(file_size);
                current.scan.stats = stats.clone();
                current.scan.tags_with_data = stats.len();
            }
            last_update = Instant::now();
        }
        if got < chunk_size {
            break;
        }
    }
    if let Ok(mut current) = state.lock() {
        current.scan.bytes_done = file_size;
        current.scan.bytes_total = file_size;
        current.scan.format = format;
        current.scan.stats = stats.clone();
        current.scan.tags_with_data = stats.len();
        current.scan.running = false;
        current.scan.finished = true;
        current.scan.error.clear();
    }
    Ok(())
}

fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let y = year - if month <= 2 { 1 } else { 0 };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = month + if month > 2 { -3 } else { 9 };
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn parse_local_datetime(input: &str) -> Result<(u64, i64), String> {
    if !matches!(input.len(), 16 | 19)
        || !input.bytes().enumerate().all(|(i, b)| match i {
            4 | 7 => b == b'-',
            10 => b == b'T',
            13 | 16 => b == b':',
            _ => b.is_ascii_digit(),
        })
    {
        return Err("时间格式应为 YYYY-MM-DDTHH:MM[:SS]".into());
    }
    let (date, time) = input.split_once('T').ok_or("时间格式无效")?;
    let mut d = date.split('-');
    let year: i64 = d
        .next()
        .and_then(|v| v.parse().ok())
        .ok_or("日期年份无效")?;
    let month: i64 = d
        .next()
        .and_then(|v| v.parse().ok())
        .ok_or("日期月份无效")?;
    let day: i64 = d
        .next()
        .and_then(|v| v.parse().ok())
        .ok_or("日期日份无效")?;
    if !(1602..=9999).contains(&year)
        || d.next().is_some()
        || !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
    {
        return Err("日期超出有效范围".into());
    }
    let mut t = time.split(':');
    let hour: i64 = t
        .next()
        .and_then(|v| v.parse().ok())
        .ok_or("时间小时无效")?;
    let minute: i64 = t
        .next()
        .and_then(|v| v.parse().ok())
        .ok_or("时间分钟无效")?;
    let second: i64 = t.next().and_then(|v| v.parse().ok()).unwrap_or(0);
    if !(0..=23).contains(&hour) || !(0..=59).contains(&minute) || !(0..=59).contains(&second) {
        return Err("时间超出有效范围".into());
    }
    let day_number = days_from_civil(year, month, day);
    let (check_y, check_m, check_d) = civil_from_days(day_number);
    if (year, month, day) != (check_y, check_m, check_d) {
        return Err("日期不存在".into());
    }
    let unix_local = day_number * 86_400 + hour * 3600 + minute * 60 + second;
    let unix_utc = unix_local - 8 * 3600;
    if unix_utc < -11_644_473_600 {
        return Err("日期超出支持范围".into());
    }
    let filetime = (unix_utc + 11_644_473_600) as u64 * 10_000_000;
    Ok((filetime, day_number))
}

fn report_files(directory: &str, first_day: i64, last_day: i64) -> Result<Vec<PathBuf>, String> {
    if last_day < first_day {
        return Err("结束时间必须晚于开始时间".into());
    }
    if last_day - first_day > 3660 {
        return Err("单次时间范围最多支持 10 年，请缩小范围".into());
    }
    if directory.trim().is_empty() {
        return Err("请先填写 LGH 历史目录".into());
    }
    let root = Path::new(directory);
    let mut files = Vec::new();
    for day_number in first_day..=last_day {
        let (year, month, day) = civil_from_days(day_number);
        let names = [
            format!("{:02}{month:02}{day:02}00.lgh", year.rem_euclid(100)),
            format!("{year:04}{month:02}{day:02}.lgh"),
            format!("{:02}{month:02}{day:02}.lgh", year.rem_euclid(100)),
        ];
        let found = names
            .iter()
            .map(|name| root.join(name))
            .find(|path| path.is_file());
        match found {
            Some(path) => files.push(path),
            None => return Err(format!("缺少日期 {year:04}-{month:02}-{day:02} 对应的 LGH 文件。已检查命名格式 YYMMDD00.lgh、YYYYMMDD.lgh 和 YYMMDD.lgh，目录 {}", root.display())),
        }
    }
    Ok(files)
}

fn update_report(state: &Arc<Mutex<AppState>>, change: impl FnOnce(&mut ReportStatus)) {
    if let Ok(mut app) = state.lock() {
        change(&mut app.report);
    }
}

fn count_report_records(
    request: &ReportRequest,
    state: &Arc<Mutex<AppState>>,
) -> Result<(u64, u64, String), String> {
    let selected: HashSet<&str> = request.tags.iter().map(String::as_str).collect();
    let total_bytes: u64 = request
        .files
        .iter()
        .map(|p| fs::metadata(p).map(|m| m.len()).unwrap_or(0))
        .sum();
    let mut done = 0u64;
    let mut count = 0u64;
    let mut format = String::new();
    for path in &request.files {
        let (block_size, start, detected) = detect_lgh(path)?;
        if format.is_empty() {
            format = detected;
        }
        let mut file = open_lgh_readonly(path)?;
        use std::io::{Seek, SeekFrom};
        file.seek(SeekFrom::Start(start))
            .map_err(|e| format!("定位 LGH 文件失败: {e}"))?;
        let mut chunk = vec![0u8; block_size * CHUNK_BLOCKS];
        loop {
            let got = file
                .read(&mut chunk)
                .map_err(|e| format!("预估时读取 {} 失败: {e}", path.display()))?;
            let aligned = got / block_size * block_size;
            for block in chunk[..aligned].chunks_exact(block_size) {
                let (valid, name_off, n_off, rec_off, maximum) = if block_size == NEW_BLOCK {
                    (
                        matches!(read_u32(block, 0), 0x0001_1bbc | 0x0002_1bbc | 0x0003_1bbc),
                        16,
                        4,
                        248,
                        28,
                    )
                } else {
                    (
                        matches!(
                            &block[..4],
                            [0xec, 0x13, 0x01, 0x00]
                                | [0xec, 0x13, 0x02, 0x00]
                                | [0xec, 0x13, 0x03, 0x00]
                        ),
                        16,
                        4,
                        56,
                        28,
                    )
                };
                if !valid {
                    continue;
                }
                let raw = block[name_off..name_off + 40]
                    .split(|b| *b == 0)
                    .next()
                    .unwrap_or_default();
                let Ok(name) = std::str::from_utf8(raw) else {
                    continue;
                };
                if !selected.contains(name) {
                    continue;
                }
                let n = (read_u32(block, n_off) as usize).min(maximum);
                for index in 0..n {
                    let pos = rec_off + index * 16;
                    if pos + 16 > block_size {
                        break;
                    }
                    let ts = read_u64(block, pos);
                    if ts >= request.start
                        && ts <= request.end
                        && f64::from_bits(read_u64(block, pos + 8)).is_finite()
                    {
                        count += 1;
                    }
                }
            }
            done += aligned as u64;
            let progress = done.min(total_bytes);
            update_report(state, |s| {
                s.bytes_done = progress;
                s.bytes_total = total_bytes;
                s.records = count;
            });
            if got < chunk.len() {
                break;
            }
        }
    }
    Ok((count, total_bytes, format))
}

fn available_disk_bytes(path: &Path) -> u64 {
    #[cfg(windows)]
    unsafe {
        use std::os::windows::ffi::OsStrExt;
        #[link(name = "Kernel32")]
        extern "system" {
            fn GetDiskFreeSpaceExW(
                root: *const u16,
                available: *mut u64,
                total: *mut u64,
                free: *mut u64,
            ) -> i32;
        }
        let mut wide: Vec<u16> = path.as_os_str().encode_wide().collect();
        wide.push(0);
        let mut available = 0u64;
        let mut total = 0u64;
        let mut free = 0u64;
        if GetDiskFreeSpaceExW(wide.as_ptr(), &mut available, &mut total, &mut free) != 0 {
            return available;
        }
    }
    8 * 1024 * 1024 * 1024
}

fn available_memory_bytes() -> Option<u64> {
    #[cfg(windows)]
    unsafe {
        #[repr(C)]
        struct MemoryStatusEx {
            length: u32,
            memory_load: u32,
            total_phys: u64,
            avail_phys: u64,
            total_page_file: u64,
            avail_page_file: u64,
            total_virtual: u64,
            avail_virtual: u64,
            avail_extended_virtual: u64,
        }
        #[link(name = "Kernel32")]
        extern "system" {
            fn GlobalMemoryStatusEx(buffer: *mut MemoryStatusEx) -> i32;
        }
        let mut status = MemoryStatusEx {
            length: std::mem::size_of::<MemoryStatusEx>() as u32,
            memory_load: 0,
            total_phys: 0,
            avail_phys: 0,
            total_page_file: 0,
            avail_page_file: 0,
            total_virtual: 0,
            avail_virtual: 0,
            avail_extended_virtual: 0,
        };
        if GlobalMemoryStatusEx(&mut status) != 0 {
            return Some(status.avail_phys);
        }
    }
    None
}

fn build_report(request: &ReportRequest, state: Arc<Mutex<AppState>>) -> Result<(), String> {
    update_report(&state, |s| {
        s.phase = "预估记录数".into();
        s.message = "正在按时间范围扫描每日文件".into();
    });
    let (record_count, total_bytes, format) = count_report_records(request, &state)?;
    let estimate = record_count
        .saturating_mul(80)
        .saturating_add(request.tags.len() as u64 * 256)
        .saturating_add(32 * 1024);
    let interval_ticks = request.interval_secs.saturating_mul(10_000_000).max(1);
    let export_rows = (request.tags.len() as u64)
        .saturating_mul((request.end - request.start) / interval_ticks + 1);
    let export_bytes = export_rows
        .saturating_mul(
            64 + request
                .tags
                .iter()
                .map(|n| n.len() as u64)
                .max()
                .unwrap_or(0),
        )
        .saturating_add(1024);
    let data_dir = request.dataset_dir.clone();
    fs::create_dir_all(&data_dir).map_err(|e| format!("创建数据集目录失败: {e}"))?;
    if available_memory_bytes().is_some_and(|available| available < 128 * 1024 * 1024) {
        return Err("当前可用物理内存低于 128 MB。程序采用流式处理以限制内存占用，请关闭其他大型程序后重试。".into());
    }
    let max_bytes = (available_disk_bytes(&data_dir) / 5).min(20 * 1024 * 1024 * 1024);
    if estimate > max_bytes {
        return Err(format!("预计 SQLite 数据集约 {}，当前目录可用空间约 {}。为保留磁盘余量，本次上限为 {}。请缩短时间范围或减少点位。", human_bytes(estimate), human_bytes(available_disk_bytes(&data_dir)), human_bytes(max_bytes)));
    }
    if record_count == 0 {
        return Err("所选时间范围内没有找到已选标签的记录。".into());
    }
    let export_warning = if export_rows > 5_000_000 {
        "。当前采样间隔下 CSV 预计超过 500 万行，请增大间隔后导出"
    } else {
        ""
    };
    update_report(&state, |s| {
        s.phase = "生成数据集".into();
        s.message = format!("格式 {format}，预计 {record_count} 条原始记录，SQLite 约 {}。所选间隔的 CSV 最多约 {} 行 / {}{}", human_bytes(estimate), export_rows, human_bytes(export_bytes), export_warning);
        s.estimated_bytes = estimate;
        s.estimated_export_rows = export_rows;
        s.estimated_export_bytes = export_bytes;
        s.records = 0;
        s.bytes_done = 0;
        s.bytes_total = total_bytes;
    });
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dataset = data_dir.join(format!("report_{nonce}.sqlite"));
    let mut db = Connection::open(&dataset).map_err(|e| format!("创建 SQLite 数据集失败: {e}"))?;
    db.pragma_update(None, "journal_mode", "WAL")
        .map_err(|e| format!("设置 SQLite 写入模式失败: {e}"))?;
    db.pragma_update(None, "synchronous", "NORMAL").ok();
    db.pragma_update(None, "cache_size", -32768).ok();
    db.execute_batch("CREATE TABLE tags(id INTEGER PRIMARY KEY, name TEXT NOT NULL UNIQUE); CREATE TABLE sample_runs(tag_id INTEGER NOT NULL,start_ts INTEGER NOT NULL,step_ticks INTEGER NOT NULL,record_count INTEGER NOT NULL,value REAL NOT NULL);").map_err(|e| format!("创建数据表失败: {e}"))?;
    {
        let tx = db
            .transaction()
            .map_err(|e| format!("开始数据集事务失败: {e}"))?;
        {
            let mut insert = tx
                .prepare("INSERT INTO tags(id,name) VALUES(?1,?2)")
                .map_err(|e| e.to_string())?;
            for (id, name) in request.tags.iter().enumerate() {
                insert
                    .execute(params![id as i64 + 1, name])
                    .map_err(|e| format!("写入标签目录失败: {e}"))?;
            }
        }
        tx.commit().map_err(|e| format!("保存标签目录失败: {e}"))?;
    }
    let tag_ids: HashMap<&str, i64> = request
        .tags
        .iter()
        .enumerate()
        .map(|(i, name)| (name.as_str(), i as i64 + 1))
        .collect();
    let mut written = 0u64;
    let mut stored_runs = 0u64;
    let mut open_runs: HashMap<i64, SampleRun> = HashMap::new();
    for path in &request.files {
        let (block_size, start, _) = detect_lgh(path)?;
        let mut file = open_lgh_readonly(path)?;
        use std::io::{Seek, SeekFrom};
        file.seek(SeekFrom::Start(start))
            .map_err(|e| e.to_string())?;
        let mut chunk = vec![0u8; block_size * CHUNK_BLOCKS];
        loop {
            let got = file
                .read(&mut chunk)
                .map_err(|e| format!("读取 {} 失败: {e}", path.display()))?;
            let aligned = got / block_size * block_size;
            {
                let tx = db
                    .transaction()
                    .map_err(|e| format!("开始批量写入失败: {e}"))?;
                {
                    let mut insert = tx
                        .prepare_cached("INSERT INTO sample_runs(tag_id,start_ts,step_ticks,record_count,value) VALUES(?1,?2,?3,?4,?5)")
                        .map_err(|e| e.to_string())?;
                    for block in chunk[..aligned].chunks_exact(block_size) {
                        let (valid, name_off, n_off, rec_off, maximum) = if block_size == NEW_BLOCK
                        {
                            (
                                matches!(
                                    read_u32(block, 0),
                                    0x0001_1bbc | 0x0002_1bbc | 0x0003_1bbc
                                ),
                                16,
                                4,
                                248,
                                28,
                            )
                        } else {
                            (
                                matches!(
                                    &block[..4],
                                    [0xec, 0x13, 0x01, 0x00]
                                        | [0xec, 0x13, 0x02, 0x00]
                                        | [0xec, 0x13, 0x03, 0x00]
                                ),
                                16,
                                4,
                                56,
                                28,
                            )
                        };
                        if !valid {
                            continue;
                        }
                        let raw = block[name_off..name_off + 40]
                            .split(|b| *b == 0)
                            .next()
                            .unwrap_or_default();
                        let Ok(name) = std::str::from_utf8(raw) else {
                            continue;
                        };
                        let Some(tag_id) = tag_ids.get(name) else {
                            continue;
                        };
                        let n = (read_u32(block, n_off) as usize).min(maximum);
                        for index in 0..n {
                            let pos = rec_off + index * 16;
                            if pos + 16 > block_size {
                                break;
                            }
                            let ts = read_u64(block, pos);
                            if ts < request.start || ts > request.end {
                                continue;
                            }
                            let value_bits = read_u64(block, pos + 8);
                            if !f64::from_bits(value_bits).is_finite() {
                                continue;
                            }
                            let extend = open_runs.get(tag_id).is_some_and(|run| {
                                run.value_bits == value_bits
                                    && ts > run.last_ts
                                    && (run.count == 1 || ts - run.last_ts == run.step_ticks)
                            });
                            if extend {
                                if let Some(run) = open_runs.get_mut(tag_id) {
                                    if run.count == 1 {
                                        run.step_ticks = ts - run.last_ts;
                                    }
                                    run.count += 1;
                                    run.last_ts = ts;
                                }
                            } else {
                                if let Some(previous) = open_runs.remove(tag_id) {
                                    write_sample_run(&mut insert, previous)?;
                                    stored_runs += 1;
                                }
                                open_runs.insert(
                                    *tag_id,
                                    SampleRun {
                                        tag_id: *tag_id,
                                        start_ts: ts,
                                        last_ts: ts,
                                        step_ticks: 0,
                                        count: 1,
                                        value_bits,
                                    },
                                );
                            }
                            written += 1;
                        }
                    }
                }
                tx.commit().map_err(|e| format!("提交数据块失败: {e}"))?;
            }
            update_report(&state, |s| {
                s.bytes_done = (s.bytes_done + aligned as u64).min(s.bytes_total);
                s.records = written;
            });
            if got < chunk.len() {
                break;
            }
        }
    }
    {
        let tx = db
            .transaction()
            .map_err(|e| format!("完成压缩片段写入失败: {e}"))?;
        let mut insert = tx.prepare("INSERT INTO sample_runs(tag_id,start_ts,step_ticks,record_count,value) VALUES(?1,?2,?3,?4,?5)").map_err(|e| e.to_string())?;
        for (_, run) in open_runs {
            write_sample_run(&mut insert, run)?;
            stored_runs += 1;
        }
        drop(insert);
        tx.commit().map_err(|e| format!("保存压缩片段失败: {e}"))?;
    }
    db.execute_batch("CREATE INDEX runs_tag_start ON sample_runs(tag_id,start_ts); CREATE INDEX runs_start ON sample_runs(start_ts);").map_err(|e| format!("创建数据索引失败: {e}"))?;
    db.execute_batch(&format!("CREATE TABLE report_info(start_ts INTEGER NOT NULL,end_ts INTEGER NOT NULL,interval_secs INTEGER NOT NULL,source_files INTEGER NOT NULL,source_records INTEGER NOT NULL,stored_runs INTEGER NOT NULL); INSERT INTO report_info VALUES({}, {}, {}, {}, {}, {});", request.start, request.end, request.interval_secs, request.files.len(), written, stored_runs)).map_err(|e| format!("保存数据集信息失败: {e}"))?;
    db.execute_batch("PRAGMA optimize; PRAGMA journal_mode=DELETE;")
        .ok();
    drop(db);
    let actual_size = fs::metadata(&dataset).map(|m| m.len()).unwrap_or(0);
    update_report(&state, |s| {
        s.running = false;
        s.phase = "完成".into();
        s.message = format!(
            "数据集已生成，保留 {written} 条原始记录并压缩为 {stored_runs} 个连续值片段，文件大小 {}",
            human_bytes(actual_size),
        );
        s.dataset_path = dataset.display().to_string();
        s.records = written;
        s.bytes_done = s.bytes_total;
    });
    Ok(())
}

fn human_bytes(bytes: u64) -> String {
    if bytes >= 1024 * 1024 * 1024 {
        format!("{:.2} GB", bytes as f64 / (1024.0 * 1024.0 * 1024.0))
    } else if bytes >= 1024 * 1024 {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    } else if bytes >= 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else {
        format!("{bytes} B")
    }
}

fn dataset_payload(
    path: &str,
    offset: u64,
    limit: u64,
    stats_offset: u64,
    requested_start: Option<u64>,
    requested_end: Option<u64>,
    stats_only: bool,
) -> Result<String, String> {
    if path.is_empty() {
        return Err("尚未生成数据集".into());
    }
    let db = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|e| format!("打开数据集失败: {e}"))?;
    let (dataset_start, dataset_end): (u64, u64) = db
        .query_row("SELECT start_ts,end_ts FROM report_info LIMIT 1", [], |r| {
            Ok((r.get::<_, i64>(0)? as u64, r.get::<_, i64>(1)? as u64))
        })
        .map_err(|e| format!("读取数据集时间范围失败: {e}"))?;
    let start = requested_start.unwrap_or(dataset_start).max(dataset_start);
    let end = requested_end.unwrap_or(dataset_end).min(dataset_end);
    if end < start {
        return Err("分析时间段与数据集范围没有交集".into());
    }
    let overlap = "CASE WHEN step_ticks=0 THEN CASE WHEN start_ts BETWEEN ?1 AND ?2 THEN 1 ELSE 0 END ELSE MAX(0,MIN(record_count-1,(?2-start_ts)/step_ticks)-MAX(0,(?1-start_ts+step_ticks-1)/step_ticks)+1) END";
    let (total,segments):(u64,u64)=if start==dataset_start && end==dataset_end {
        db.query_row("SELECT source_records,stored_runs FROM report_info",[],|r|Ok((r.get::<_,i64>(0)? as u64,r.get::<_,i64>(1)? as u64)))
    }else{
        db.query_row(&format!("SELECT COALESCE(SUM({overlap}),0),COUNT(*) FROM sample_runs WHERE start_ts<=?2 AND ({overlap})>0"),params![start as i64,end as i64],|r|Ok((r.get::<_,i64>(0)? as u64,r.get::<_,i64>(1)? as u64)))
    }.map_err(|e|e.to_string())?;
    let tag_total: u64 = db
        .query_row("SELECT COUNT(*) FROM tags", [], |r| r.get::<_, i64>(0))
        .map_err(|e| e.to_string())? as u64;
    let mut stats = Vec::new();
    if stats_only {
        let stats_sql = format!("WITH page AS (SELECT id,name FROM tags ORDER BY name LIMIT 200 OFFSET ?3), clipped AS (SELECT tag_id,value,{overlap} AS n FROM sample_runs WHERE tag_id IN (SELECT id FROM page) AND start_ts<=?2 AND (step_ticks=0 AND start_ts>=?1 OR step_ticks>0 AND start_ts+step_ticks*(record_count-1)>=?1)) SELECT tags.name,COALESCE(SUM(clipped.n),0),MIN(CASE WHEN clipped.n>0 THEN clipped.value END),MAX(CASE WHEN clipped.n>0 THEN clipped.value END),CASE WHEN SUM(clipped.n)>0 THEN SUM(clipped.value*clipped.n)/SUM(clipped.n) END FROM page AS tags LEFT JOIN clipped ON clipped.tag_id=tags.id GROUP BY tags.id ORDER BY tags.name");
        let mut statement = db.prepare(&stats_sql).map_err(|e| e.to_string())?;
        let rows = statement
            .query_map(
                params![start as i64, end as i64, stats_offset as i64],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, i64>(1)? as u64,
                        r.get::<_, Option<f64>>(2)?,
                        r.get::<_, Option<f64>>(3)?,
                        r.get::<_, Option<f64>>(4)?,
                    ))
                },
            )
            .map_err(|e| e.to_string())?;
        for row in rows {
            let (name, count, min, max, avg) = row.map_err(|e| e.to_string())?;
            stats.push(format!(
                "{{\"name\":\"{}\",\"count\":{},\"min\":{},\"max\":{},\"avg\":{}}}",
                json_escape(&name),
                count,
                min.map(|v| v.to_string()).unwrap_or("null".into()),
                max.map(|v| v.to_string()).unwrap_or("null".into()),
                avg.map(|v| v.to_string()).unwrap_or("null".into())
            ));
        }
    }
    let mut rows_json = Vec::new();
    if !stats_only {
        let runs_sql=format!("SELECT tags.name,CASE WHEN r.step_ticks=0 THEN r.start_ts ELSE r.start_ts+MAX(0,(?1-r.start_ts+r.step_ticks-1)/r.step_ticks)*r.step_ticks END,CASE WHEN r.step_ticks=0 THEN r.start_ts ELSE r.start_ts+MIN(r.record_count-1,(?2-r.start_ts)/r.step_ticks)*r.step_ticks END,CASE WHEN r.step_ticks=0 THEN 1 ELSE MAX(0,MIN(r.record_count-1,(?2-r.start_ts)/r.step_ticks)-MAX(0,(?1-r.start_ts+r.step_ticks-1)/r.step_ticks)+1) END,r.value FROM sample_runs r JOIN tags ON tags.id=r.tag_id WHERE r.start_ts<=?2 AND (r.step_ticks=0 AND r.start_ts>=?1 OR r.step_ticks>0 AND r.start_ts+r.step_ticks*(r.record_count-1)>=?1) AND ({overlap})>0 ORDER BY r.start_ts,r.rowid LIMIT ?3 OFFSET ?4");
        let mut statement = db.prepare(&runs_sql).map_err(|e| e.to_string())?;
        let rows = statement
            .query_map(
                params![
                    start as i64,
                    end as i64,
                    limit.min(500) as i64,
                    offset as i64
                ],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, i64>(1)?,
                        r.get::<_, i64>(2)?,
                        r.get::<_, i64>(3)?,
                        r.get::<_, f64>(4)?,
                    ))
                },
            )
            .map_err(|e| e.to_string())?;
        for row in rows {
            let (name, first, last, count, value) = row.map_err(|e| e.to_string())?;
            rows_json.push(format!("{{\"name\":\"{}\",\"time\":\"{}\",\"last_time\":\"{}\",\"count\":{},\"value\":{}}}",json_escape(&name),filetime_local(first as u64),filetime_local(last as u64),count,value));
        }
    }
    Ok(format!("{{\"total\":{total},\"segments\":{segments},\"tag_total\":{tag_total},\"offset\":{offset},\"stats_offset\":{stats_offset},\"limit\":{},\"range_start\":\"{}\",\"range_end\":\"{}\",\"stats\":[{}],\"rows\":[{}]}}",limit.min(500),filetime_local(start),filetime_local(end),stats.join(","),rows_json.join(",")))
}

fn export_dataset_csv(
    path: &str,
    output_dir: &Path,
    names: &[String],
    interval_secs: u64,
    start: Option<u64>,
    end: Option<u64>,
) -> Result<(PathBuf, u64), String> {
    if interval_secs == 0 {
        return Err("采样间隔必须大于 0 秒".into());
    }
    let db = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|e| format!("打开数据集失败: {e}"))?;
    let (dataset_start, dataset_end): (u64, u64) = db
        .query_row("SELECT start_ts,end_ts FROM report_info LIMIT 1", [], |r| {
            Ok((r.get::<_, i64>(0)? as u64, r.get::<_, i64>(1)? as u64))
        })
        .map_err(|e| format!("读取数据集范围失败: {e}"))?;
    let start = start.unwrap_or(dataset_start).max(dataset_start);
    let end = end.unwrap_or(dataset_end).min(dataset_end);
    if end < start {
        return Err("导出起止时间无有效交集".into());
    }
    let max_rows = (names.len() as u64)
        .saturating_mul((end - start) / interval_secs.saturating_mul(10_000_000).max(1) + 1);
    let dir = output_dir.to_path_buf();
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    if names.is_empty() {
        return Err("请选择导出点位".into());
    }
    let mem = available_memory_bytes().unwrap_or(512 << 20);
    let cpu = thread::available_parallelism().map_or(1, usize::from) as u64;
    let disk = available_disk_bytes(&dir);
    let row_size = 64 + names.iter().map(|x| x.len() as u64).max().unwrap_or(0);
    let estimated = max_rows.saturating_mul(row_size).saturating_add(1024);
    let budget = (disk / 5).min(1 << 30).saturating_sub(1024);
    let cap = (budget / row_size)
        .min(5_000_000)
        .min(cpu.saturating_mul(750_000))
        .min(mem / 256);
    let per_tag = cap / names.len() as u64;
    if per_tag == 0 || mem < 128 << 20 {
        return Err("可用磁盘或内存不足，请释放资源或减少点位".into());
    }
    let minimum =
        ((end - start) / per_tag / 10_000_000 + 1).max(if end - start >= 86400 * 10_000_000 {
            5
        } else {
            1
        });
    if interval_secs < minimum || max_rows > cap {
        return Err(format!("预计最多 {max_rows} 行、约 {}。本机 {cpu} 个逻辑处理器，可用内存 {}，磁盘剩余 {}，本次上限 {cap} 行。跨度达到 24 小时后至少间隔 5 秒，以减少长时间写盘。建议间隔 ≥ {minimum} 秒，或缩短范围、减少点位。",human_bytes(estimated),human_bytes(mem),human_bytes(disk)));
    }
    let out = dir.join(format!(
        "export_{}.csv",
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    ));
    let mut file =
        std::io::BufWriter::new(File::create_new(&out).map_err(|e| format!("创建 CSV 失败: {e}"))?);
    file.write_all(b"\xef\xbb\xbfTagname,Time,Value\r\n")
        .map_err(|e| e.to_string())?;
    let mut written = 0u64;
    let mut stmt=db.prepare("SELECT start_ts,step_ticks,record_count,value,rowid FROM sample_runs WHERE tag_id=(SELECT id FROM tags WHERE name=?1) AND start_ts<=?2 ORDER BY start_ts,rowid").map_err(|e|e.to_string())?;
    for name in names {
        let mut rows = stmt
            .query_map(params![name, end as i64], |r| {
                Ok((
                    r.get::<_, i64>(0)? as u64,
                    r.get::<_, i64>(1)? as u64,
                    r.get::<_, i64>(2)? as u64,
                    r.get::<_, f64>(3)?,
                    r.get::<_, i64>(4)?,
                ))
            })
            .map_err(|e| e.to_string())?;
        let mut next = || rows.next().transpose().map_err(|e| e.to_string());
        let mut pending = next()?;
        let mut active = Vec::new();
        let mut best: Option<(u64, i64, f64)> = None;
        let step = interval_secs.saturating_mul(10_000_000);
        let mut target = start;
        let escaped = name.replace('"', "\"\"");
        while target <= end {
            // Previous runs can overlap when LGH blocks arrive out of timestamp order.
            let mut consider = |t, id, v| {
                if best.is_none_or(|(ts, r, _)| (t, id) > (ts, r)) {
                    best = Some((t, id, v))
                }
            };
            while let Some((t, stride, n, v, id)) = pending.filter(|r| r.0 <= target) {
                if n > 1 && stride > 0 {
                    if n - 1 <= (target - t) / stride {
                        consider(t + stride * (n - 1), id, v);
                        pending = next()?;
                        continue;
                    }
                    active.push((t, stride, n, v, id));
                } else {
                    consider(t, id, v);
                }
                pending = next()?;
            }
            active.retain(|&(t, stride, n, v, id)| {
                let i = ((target - t) / stride).min(n - 1);
                consider(t + i * stride, id, v);
                i < n - 1
            });
            let value = best.map(|(_, _, v)| v).or_else(|| {
                pending
                    .filter(|r| target == start && r.0 - target <= 10_000_000)
                    .map(|r| r.3)
            });
            if let Some(v) = value {
                writeln!(file, "\"{}\",{},{}", escaped, filetime_local(target), v)
                    .map_err(|e| e.to_string())?;
                written += 1;
            }
            target = target.saturating_add(step);
            if target == u64::MAX {
                break;
            }
        }
    }
    file.flush().map_err(|e| e.to_string())?;
    Ok((out, written))
}

fn json_escape(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    for ch in value.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c < ' ' => out.push(' '),
            c => out.push(c),
        }
    }
    out
}

fn write_tags_csv(path: &Path, tags: &[Tag], names: &[String]) -> Result<usize, String> {
    let wanted: HashSet<&str> = names.iter().map(String::as_str).collect();
    let mut out = File::create(path).map_err(|e| format!("无法创建点位模板: {e}"))?;
    out.write_all(b"\xef\xbb\xbfTAGname,Comment,Logged,EventLogged\r\n")
        .map_err(|e| e.to_string())?;
    let mut written = 0usize;
    for tag in tags.iter().filter(|tag| wanted.contains(tag.name.as_str())) {
        let quote = |s: &str| format!("\"{}\"", s.replace('"', "\"\""));
        writeln!(
            out,
            "{},{},{},{}",
            quote(&tag.name),
            quote(&tag.comment),
            tag.logged,
            tag.event_logged
        )
        .map_err(|e| e.to_string())?;
        written += 1;
    }
    Ok(written)
}
