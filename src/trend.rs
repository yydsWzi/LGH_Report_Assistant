use super::*;

use std::io::{Seek, SeekFrom};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};

const SECOND: u64 = 10_000_000;
static BUSY: Mutex<()> = Mutex::new(());
static CANCEL: AtomicBool = AtomicBool::new(false);
static PROGRESS: AtomicU64 = AtomicU64::new(0);

pub fn percent() -> u64 {
    PROGRESS.load(Relaxed)
}
#[derive(Default)]
pub struct Series {
    pub name: String,
    pub comment: String,
    pub kind: String,
    pub count: u64,
    pub min: f64,
    pub max: f64,
    pub mean: f64,
    pub points: Vec<(u64, f64)>,
    pub hidden: bool,
    pub color: usize,
}
pub struct Plot {
    pub curves: Vec<Series>,
    pub start: u64,
    pub end: u64,
    pub caption: String,
}
pub fn cancel() {
    CANCEL.store(true, Relaxed);
}
fn check() -> Result<(), String> {
    if CANCEL.load(Relaxed) {
        Err("趋势查询已停止".into())
    } else {
        Ok(())
    }
}

#[derive(Clone, Copy, Default, PartialEq)]
struct Point {
    order: u64,
    t: u64,
    v: f64,
}

#[derive(Clone, Default)]
struct Bucket {
    first: Point,
    last: Point,
    low: Point,
    high: Point,
}
impl Bucket {
    fn add(&mut self, a: Point, b: Point) {
        if self.first.t == 0 {
            *self = Self {
                first: a,
                last: b,
                low: a,
                high: a,
            };
            return;
        }
        if a.t < self.first.t {
            self.first = a;
        }
        if b.t >= self.last.t {
            self.last = b;
        }
        if a.v < self.low.v {
            self.low = a;
        }
        if a.v > self.high.v {
            self.high = a;
        }
    }
}
struct Curve {
    start: u64,
    end: u64,
    width: u64,
    bins: Vec<Bucket>,
    count: u64,
    mean: f64,
    range: Bucket,
}
impl Curve {
    fn new(start: u64, end: u64, width: u64) -> Self {
        Self {
            start,
            end,
            width,
            bins: vec![Bucket::default(); ((end - start) / width + 1) as usize],
            count: 0,
            mean: 0.,
            range: Bucket::default(),
        }
    }
    // Clip on the original time grid. A compressed run needs at most one visit per occupied bucket.
    fn add(&mut self, t: u64, step: u64, n: u64, v: f64) -> Result<(), String> {
        if !v.is_finite() || t > self.end {
            return Ok(());
        }
        if n == 0 || (n > 1 && step == 0) {
            return Err("数据集包含无效片段".into());
        }
        let stride = step.max(1);
        let mut i = self.start.saturating_sub(t).div_ceil(stride);
        let j = (n - 1).min((self.end - t) / stride);
        if i > j {
            return Ok(());
        }
        let amount = j - i + 1;
        self.count = self.count.checked_add(amount).ok_or("样本数量超限")?;
        let w = amount as f64 / self.count as f64;
        self.mean = if self.mean.signum() == v.signum() {
            self.mean + (v - self.mean) * w
        } else {
            self.mean * (1. - w) + v * w
        };
        self.range.add(
            Point {
                order: self.count,
                t: t + i * stride,
                v,
            },
            Point {
                order: self.count,
                t: t + j * stride,
                v,
            },
        );
        while i <= j {
            let first = t + i * stride;
            let k = (first - self.start) / self.width;
            let stop = (self.start + (k + 1) * self.width - 1).min(self.end);
            let last = j.min((stop - t) / stride);
            self.bins[k as usize].add(
                Point {
                    t: first,
                    v,
                    order: self.count,
                },
                Point {
                    order: self.count,
                    t: t + last * stride,
                    v,
                },
            );
            i = last + 1;
        }
        Ok(())
    }
    fn finish(&self, name: &str, tag: Option<&Tag>, color: usize) -> Series {
        let mut result = Series {
            name: name.into(),
            comment: tag.map(|t| t.comment.clone()).unwrap_or_default(),
            kind: tag.map(|t| t.kind.clone()).unwrap_or_default(),
            count: self.count,
            min: self.range.low.v,
            max: self.range.high.v,
            mean: self.mean,
            points: Vec::new(),
            color,
            hidden: false,
        };
        let mut prev = None;
        for b in self.bins.iter().filter(|b| b.first.t != 0) {
            let mut points = [b.first, b.low, b.high, b.last];
            points.sort_by_key(|p| (p.t, p.order));
            for p in points {
                if prev == Some(p) {
                    continue;
                }
                result.points.push((p.t, p.v));
                prev = Some(p);
            }
        }
        result
    }
}

fn read_lgh(files: &[PathBuf], names: &[&str], curves: &mut [Curve]) -> Result<u64, String> {
    let ids: HashMap<_, _> = names
        .iter()
        .enumerate()
        .map(|(i, n)| (n.as_bytes(), i))
        .collect();
    let mut sizes = Vec::new();
    for path in files {
        sizes.push(path.metadata().map_err(|e| e.to_string())?.len());
    }
    let total = sizes.iter().sum::<u64>();
    let mut done = 0;
    for (path, size) in files.iter().zip(sizes) {
        let (block, header, _) = detect_lgh(path)?;
        let (magic, offset) = if block == NEW_BLOCK {
            (0x1bbc, 248)
        } else {
            (0x13ec, 56)
        };
        let mut f = open_lgh_readonly(path)?;
        f.seek(SeekFrom::Start(header)).map_err(|e| e.to_string())?;
        let mut buf = vec![0; block * CHUNK_BLOCKS];
        let mut left = size.saturating_sub(header) / block as u64 * block as u64;
        done += size - left;
        while left > 0 {
            check()?;
            let take = left.min(buf.len() as u64) as usize;
            f.read_exact(&mut buf[..take])
                .map_err(|e| format!("读取 {} 失败: {e}", path.display()))?;
            for b in buf[..take].chunks_exact(block) {
                let op = read_u32(b, 0);
                if op & 0xffff != magic || !(1..=3).contains(&(op >> 16)) {
                    continue;
                }
                let key = b[16..56].split(|&b| b == 0).next().unwrap_or_default();
                let Some(&id) = ids.get(key) else {
                    continue;
                };
                for i in 0..read_u32(b, 4).min(28) as usize {
                    let pos = offset + i * 16;
                    let t = read_u64(b, pos);
                    if t >= curves[id].start && t <= curves[id].end {
                        curves[id].add(t, 0, 1, f64::from_bits(read_u64(b, pos + 8)))?;
                    }
                }
            }
            done += take as u64;
            left -= take as u64;
            PROGRESS.store(done * 100 / total.max(1), Relaxed);
        }
    }
    Ok(total)
}

fn read_db(db: &Connection, names: &[&str], curves: &mut [Curve]) -> Result<(), String> {
    let mut stmt = db
        .prepare(
            "SELECT r.start_ts,r.step_ticks,r.record_count,r.value FROM sample_runs r
        WHERE tag_id=(SELECT id FROM tags WHERE name=?1) AND start_ts<=?3
        AND start_ts+step_ticks*(record_count-1)>=?2 ORDER BY start_ts,rowid",
        )
        .map_err(|e| e.to_string())?;
    for (i, curve) in curves.iter_mut().enumerate() {
        let rows = stmt
            .query_map(
                params![names[i], curve.start as i64, curve.end as i64],
                |r| {
                    Ok((
                        r.get::<_, i64>(0)? as u64,
                        r.get::<_, i64>(1)? as u64,
                        r.get::<_, i64>(2)? as u64,
                        r.get::<_, f64>(3)?,
                    ))
                },
            )
            .map_err(|e| e.to_string())?;
        for row in rows {
            check()?;
            let (ts, step, n, v) = row.map_err(|e| e.to_string())?;
            curve.add(ts, step, n, v)?;
        }
        PROGRESS.store((i + 1) as u64 * 100 / names.len() as u64, Relaxed);
    }
    Ok(())
}

pub fn query(fields: &HashMap<String, String>, state: &Mutex<AppState>) -> Result<Plot, String> {
    let _lock = BUSY
        .try_lock()
        .map_err(|_| "另一项趋势查询正在运行，请稍后重试")?;
    CANCEL.store(false, Relaxed);
    PROGRESS.store(0, Relaxed);
    let now = Instant::now();
    let field = |k: &str| fields.get(k).map(String::as_str).unwrap_or("").trim();
    let names: Vec<_> = field("names")
        .lines()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    if names.is_empty() || names.len() > 16 {
        return Err("趋势图一次可查看 1–16 个点位，请调整选择。".into());
    }
    let (start, d1) = parse_local_datetime(field("start"))?;
    let (end, d2) = parse_local_datetime(field("end"))?;
    if end <= start {
        return Err("结束时间必须晚于开始时间".into());
    }
    let mem = available_memory_bytes().unwrap_or(512 << 20);
    if mem < 128 << 20 {
        return Err("当前可用内存不足 128 MB，请释放内存后重试".into());
    }
    let cpu = thread::available_parallelism().map_or(1, usize::from) as u64;
    let budget = (mem / 32 / 1024).min(8192 * cpu.min(8)).min(48000);
    let cap = (budget / names.len() as u64).min(16000);
    let span = end - start;
    let interval = field("interval")
        .parse::<u64>()
        .map_err(|_| "请输入整数秒，自动模式填 0")?;
    let pixels = field("pixels")
        .parse::<u64>()
        .unwrap_or(1000)
        .clamp(320, 3000)
        .min(cap);
    let width = if interval == 0 {
        (span + 1).div_ceil(pixels).max(10000)
    } else {
        interval
            .checked_mul(SECOND)
            .filter(|v| *v <= 3_660 * 86_400 * SECOND)
            .ok_or("显示间隔超出范围")?
    };
    if span / width + 1 > cap {
        return Err(format!("{} 个点位每条需要 {} 个时间桶，本机 {} 个逻辑处理器、可用内存 {}，当前每条上限 {cap} 桶。请改用自动间隔，或至少 {} 秒。",names.len(),span/width+1,cpu,human_bytes(mem),span/cap/SECOND+1));
    }
    let mut curves: Vec<_> = names
        .iter()
        .map(|_| Curve::new(start, end, width))
        .collect();
    let info = match field("source") {
        "scan" => {
            let scan = state.lock().map_err(|_| "服务不可用")?.scan.path.clone();
            if scan.is_empty() || field("path") != scan {
                return Err("扫描文件已切换，请重新扫描".into());
            }
            let bytes = read_lgh(&[PathBuf::from(scan)], &names, &mut curves)?;
            format!("单文件 · {}", human_bytes(bytes))
        }
        "lgh" => {
            if field("dir").is_empty() {
                return Err("请在工程设置中填写 LGH 历史目录".into());
            }
            let files = report_files(field("dir"), d1, d2)?;
            let bytes = read_lgh(&files, &names, &mut curves)?;
            format!("{} 份 LGH · {}", files.len(), human_bytes(bytes))
        }
        "db" => {
            let path = state
                .lock()
                .map_err(|_| "服务不可用")?
                .report
                .dataset_path
                .clone();
            if path.is_empty() || path != field("path") {
                return Err("当前数据集已更改，请重新载入".into());
            }
            let db = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
                .map_err(|e| e.to_string())?;
            let (lo, hi): (u64, u64) = db
                .query_row("SELECT start_ts,end_ts FROM report_info", [], |r| {
                    Ok((r.get::<_, i64>(0)? as u64, r.get::<_, i64>(1)? as u64))
                })
                .map_err(|e| e.to_string())?;
            if start < lo || end > hi {
                return Err(format!(
                    "请将查询范围设在数据集内：{} 至 {}",
                    filetime_local(lo),
                    filetime_local(hi)
                ));
            }
            read_db(&db, &names, &mut curves)?;
            "SQLite 数据集".to_string()
        }
        _ => return Err("请选择趋势数据源".into()),
    };
    let tags: Vec<_> = {
        let app = state.lock().map_err(|_| "服务不可用")?;
        names
            .iter()
            .map(|name| app.tags.iter().find(|t| t.name == *name).cloned())
            .collect()
    };
    let curves: Vec<_> = curves
        .iter()
        .enumerate()
        .map(|(i, c)| c.finish(names[i], tags[i].as_ref(), i))
        .collect();
    let samples = curves.iter().map(|c| c.count).sum::<u64>();
    let drawn = curves.iter().map(|c| c.points.len()).sum::<usize>();
    let caption = format!(
        "{}   ·   {} 条原始样本   /   {} 绘图点   ·   {:.3} 秒 / 段   ·   {} ms",
        info,
        samples,
        drawn,
        width as f64 / SECOND as f64,
        now.elapsed().as_millis()
    );
    Ok(Plot {
        curves,
        start,
        end,
        caption,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn same_timestamp_pulse() {
        let mut c = Curve::new(10, 100, 10);
        c.add(12, 0, 1, 7.).unwrap();
        c.add(12, 0, 1, 6.).unwrap();
        assert_eq!(c.finish("A", None, 0).points, vec![(12, 7.), (12, 6.)]);
    }
    #[test]
    fn compressed_clipping_and_gap() {
        let mut c = Curve::new(11, 39, 10);
        c.add(10, 10, 5, 2.).unwrap();
        c.add(10, 30, 2, 100.).unwrap();
        assert_eq!(
            (c.count, c.range.first.t, c.range.last.t, c.mean),
            (2, 20, 30, 2.)
        );
    }
    #[test]
    fn peaks_survive_out_of_order() {
        let mut c = Curve::new(10, 100, 100);
        for (t, v) in [(15, 1.), (14, 9.), (13, -3.), (16, 2.), (12, 1.)] {
            c.add(t, 0, 1, v).unwrap();
        }
        let b = &c.bins[0];
        assert_eq!(
            (b.first.t, b.last.t, b.high.v, b.low.v, c.count),
            (12, 16, 9., -3., 5)
        );
    }
}
