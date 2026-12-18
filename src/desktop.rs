use super::ui::{DataRow, Desk, Entry};
use super::*;
use slint::{ComponentHandle, Model, SharedString, Timer, TimerMode};
use std::{cell::RefCell, rc::Rc, sync::mpsc};
type Res<T = ()> = Result<T, String>;
const SEC: u64 = 10_000_000;
const EPOCH: u64 = 11_644_473_600;
const PAGE: usize = 150;
fn now() -> u64 {
    (EPOCH
        + SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs())
        * SEC
}
fn set_time(ui: &Desk, a: u64, b: u64) {
    ui.set_start(filetime_local(a).into());
    ui.set_end(filetime_local(b).into())
}
fn times(ui: &Desk) -> Res<(u64, u64)> {
    let a = parse_local_datetime(&ui.get_start().trim().replace(' ', "T"))?.0;
    let b = parse_local_datetime(&ui.get_end().trim().replace(' ', "T"))?.0;
    if a >= b {
        return Err("结束时间应晚于开始时间".into());
    }
    Ok((a, b))
}
fn interval(ui: &Desk) -> Res<u64> {
    ui.get_csv_step()
        .trim()
        .parse::<u64>()
        .ok()
        .filter(|i| *i > 0 && *i <= 316224000)
        .ok_or("请输入有效的导出间隔（整数秒）".into())
}
fn fail(ui: &Desk, e: String) {
    ui.set_follow(false);
    ui.set_status(format!("提示   ·   {e}").into());
}
fn output(ui: &Desk) -> Res<PathBuf> {
    let configured = ui.get_output();
    let path = report_output::resolve(configured.trim())?;
    if configured.trim().is_empty() {
        ui.set_output(path.to_string_lossy().as_ref().into());
    }
    Ok(path)
}
fn save(ui: &Desk) -> Res {
    save_config(
        ui.get_project().trim(),
        ui.get_history().trim(),
        ui.get_points().trim(),
        &output(ui)?.to_string_lossy(),
    )
    .map_err(|e| e.to_string())
}
#[derive(Default)]
struct Request {
    names: Vec<String>,
    window: Option<(u64, u64)>,
}
fn parse_request(text: &str) -> Res<Request> {
    let mut result = Request::default();
    let mut seen = HashSet::new();
    let (mut start, mut len) = (None, None);
    let mut ended = false;
    for line in text.trim_start_matches('\u{feff}').lines() {
        let name = line
            .split(',')
            .next()
            .unwrap_or("")
            .trim()
            .trim_matches('"')
            .trim();
        if ["END", "#END", "[END]"].contains(&name.to_ascii_uppercase().as_str()) {
            ended = true;
            break;
        }
        if name.is_empty() || name.eq_ignore_ascii_case("TAGname") {
            continue;
        }
        if let Some(s) = name.strip_prefix("@START=") {
            start = Some(
                s.trim()
                    .parse::<u64>()
                    .map_err(|_| "运行点表 @START 无效")?,
            );
            continue;
        }
        if let Some(s) = name.strip_prefix("@LENGTH=") {
            len = Some(
                s.trim()
                    .parse::<u64>()
                    .map_err(|_| "运行点表 @LENGTH 无效")?,
            );
            continue;
        }
        if seen.insert(name.to_ascii_uppercase()) {
            result.names.push(name.into())
        }
    }
    if start.is_some() || len.is_some() {
        if !ended {
            return Err("带时间范围的运行点表缺少 END，请确认 InTouch 已写完".into());
        }
        let a = start
            .filter(|v| *v <= 253402300799)
            .ok_or("运行点表缺少有效的 @START")?;
        let d = len
            .filter(|v| *v > 0 && *v <= 3660 * 86400 && a + *v < 253402272000)
            .ok_or("运行点表缺少有效的 @LENGTH")?;
        result.window = Some(((a + EPOCH) * SEC, (a + d + EPOCH) * SEC));
    }
    if result.names.is_empty() {
        return Err("运行点表中没有已分配的曲线".into());
    }
    Ok(result)
}
fn read_request(path: &str) -> Res<Request> {
    let mut bytes = Vec::new();
    File::open(path.trim())
        .and_then(|f| f.take(16 * 1024 * 1024 + 1).read_to_end(&mut bytes))
        .map_err(|e| format!("读取运行点表失败 {path}  {e}"))?;
    if bytes.len() > 16 * 1024 * 1024 {
        return Err("运行点表超过 16 MiB，请选择点位 TXT 或 CSV 文件".into());
    }
    parse_request(&String::from_utf8(bytes).unwrap_or_else(|e| decode_comment(e.as_bytes())))
}
type Cells = [String; 5];
fn display_rows(ui: &Desk, rows: Vec<Cells>) {
    ui.set_data_lines(chart::model(
        rows.into_iter()
            .map(|[a, b, c, d, e]| DataRow {
                a: a.into(),
                b: b.into(),
                c: c.into(),
                d: d.into(),
                e: e.into(),
            })
            .collect(),
    ))
}
struct Db {
    path: String,
    names: Vec<String>,
    a: u64,
    b: u64,
    step: u64,
}
fn open_db(path: String) -> Res<Db> {
    let db = Connection::open_with_flags(&path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|e| format!("打开数据集失败 {e}"))?;
    db.prepare("SELECT tag_id,start_ts,step_ticks,record_count,value FROM sample_runs")
        .map_err(|_| "文件并非 LGH 数据集")?;
    let (a, b, step) = db
        .query_row(
            "SELECT start_ts,end_ts,interval_secs FROM report_info",
            [],
            |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, i64>(2)?,
                ))
            },
        )
        .map_err(|e| e.to_string())?;
    if a <= 0 || b <= a || step <= 0 {
        return Err("数据集范围无效".into());
    }
    let mut stmt = db
        .prepare("SELECT name FROM tags ORDER BY id")
        .map_err(|e| e.to_string())?;
    let names = stmt
        .query_map([], |r| r.get(0))
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<String>, _>>()
        .map_err(|e| e.to_string())?;
    if names.is_empty() {
        return Err("数据集点位为空".into());
    }
    Ok(Db {
        path,
        names,
        a: a as u64,
        b: b as u64,
        step: step as u64,
    })
}
enum ResultData {
    Loaded(Vec<Tag>, String, Option<Request>, Option<String>, bool),
    Plot(trend::Plot),
    Database(Db, bool),
    Scan(u64, u64, String),
    Table(Vec<Cells>, usize, String),
    Note(String),
}
struct State {
    shared: Arc<Mutex<AppState>>,
    tx: mpsc::Sender<Res<ResultData>>,
    names: Vec<String>,
    db_names: Vec<String>,
    db: Option<Db>,
    from_db: bool,
    scan_source: Option<String>,
    page: usize,
    data_page: usize,
    data_total: usize,
    plot: Option<trend::Plot>,
    plotted_source: String,
    origin: Option<(u64, u64, String)>,
    axis: (f64, f64),
    size: (i32, i32),
    last: Instant,
    task: String,
}
impl State {
    fn spawn(
        &mut self,
        ui: &Desk,
        name: &str,
        f: impl FnOnce(Arc<Mutex<AppState>>) -> Res<ResultData> + Send + 'static,
    ) -> Res {
        if ui.get_busy() {
            return Err("请等待当前任务完成".into());
        }
        ui.set_busy(true);
        ui.set_status(format!("{name}…").into());
        self.task = name.to_string();
        let tx = self.tx.clone();
        let shared = self.shared.clone();
        thread::spawn(move || {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(shared)))
                .unwrap_or_else(|_| Err("后台任务异常，请检查输入文件".into()));
            let _ = tx.send(result);
        });
        Ok(())
    }
    fn chosen(&self) -> &Vec<String> {
        if self.from_db {
            &self.db_names
        } else {
            &self.names
        }
    }
    fn chosen_mut(&mut self) -> &mut Vec<String> {
        if self.from_db {
            &mut self.db_names
        } else {
            &mut self.names
        }
    }
    fn selected(&self) -> Res<Vec<String>> {
        if self.chosen().is_empty() {
            Err("请在点位字典勾选标签".into())
        } else {
            Ok(self.chosen().clone())
        }
    }
    fn tally(&self, ui: &Desk) {
        ui.set_tally(format!("已选 {} 点", self.chosen().len()).into());
        ui.set_source(
            if self.from_db {
                "SQLite 数据集"
            } else if self.scan_source.is_some() {
                "单文件预览"
            } else {
                "LGH 历史目录"
            }
            .into(),
        );
    }
    fn tags(&mut self, ui: &Desk) {
        self.tally(ui);
        let app = self.shared.lock().unwrap();
        let chosen = self
            .chosen()
            .iter()
            .map(String::as_str)
            .collect::<HashSet<_>>();
        let search = ui.get_filter().trim().to_lowercase();
        let scope = ui.get_scope();
        let names = if self.from_db {
            self.db
                .as_ref()
                .map(|d| d.names.as_slice())
                .unwrap_or_default()
        } else {
            &[]
        };
        let extras: Vec<_> = if self.from_db || scope == 3 || app.tags.is_empty() {
            let by_id: HashMap<_, _> = app.tags.iter().map(|t| (&t.name, t)).collect();
            (if scope == 3 || !self.from_db {
                self.chosen().as_slice()
            } else {
                names
            })
            .iter()
            .map(|n| {
                by_id.get(n).map(|t| (*t).clone()).unwrap_or_else(|| Tag {
                    name: n.clone(),
                    comment: String::new(),
                    kind: if self.from_db {
                        "库内点位"
                    } else {
                        "运行点表"
                    }
                    .into(),
                    logged: self.from_db,
                    event_logged: false,
                })
            })
            .collect()
        } else {
            vec![]
        };
        let src = if self.from_db || scope == 3 || app.tags.is_empty() {
            &extras
        } else {
            &app.tags
        };
        let mut tags: Vec<_> = src
            .iter()
            .filter(|t| match scope {
                0 => t.logged || self.from_db || app.tags.is_empty(),
                2 => t.event_logged,
                3 => chosen.contains(t.name.as_str()),
                _ => true,
            })
            .filter(|t| {
                search.is_empty()
                    || t.name.to_lowercase().contains(&search)
                    || t.comment.to_lowercase().contains(&search)
            })
            .collect();
        let sort = ui.get_sort_idx();
        tags.sort_by(|a, b| match sort {
            1 => a.comment.cmp(&b.comment),
            2 => a.kind.cmp(&b.kind),
            _ => a.name.cmp(&b.name),
        });
        if ui.get_descending() {
            tags.reverse()
        }
        let total = tags.len();
        let pages = total.div_ceil(PAGE).max(1);
        let page = self.page.min(pages - 1);
        let items = tags
            .iter()
            .skip(page * PAGE)
            .take(PAGE)
            .map(|t| Entry {
                name: t.name.as_str().into(),
                note: t.comment.as_str().into(),
                kind: t.kind.as_str().into(),
                active: chosen.contains(t.name.as_str()),
                logged: t.logged,
                evented: t.event_logged,
            })
            .collect();
        ui.set_page_count(
            format!(
                "筛选 {} 个点位     ·     第 {} / {} 页",
                total,
                page + 1,
                pages
            )
            .into(),
        );
        ui.set_tags(chart::model(items));
        self.page = page;
    }
    fn load(&mut self, ui: &Desk, auto: bool, db: Option<String>) -> Res {
        let project = ui.get_project().to_string();
        let points = ui.get_points().to_string();
        self.spawn(ui, "读取工程", move |_| {
            let request = if !auto || points.is_empty() || db.is_some() {
                None
            } else {
                Some(read_request(&points))
            };
            let (tags, mut message) = if project.is_empty() {
                (vec![], "未选择工程，可使用运行点表或 SQLite。".to_string())
            } else {
                load_dictionary(&project).unwrap_or_else(|e| (vec![], e))
            };
            let request = match request {
                Some(Ok(r)) => Some(r),
                Some(Err(e)) => {
                    message = format!("{e}   {message}");
                    None
                }
                None => {
                    if auto && db.is_none() {
                        message =
                            "请在工程设置中指定运行点表路径并保存，再使用 --trend 启动。".into()
                    }
                    None
                }
            };
            Ok(ResultData::Loaded(tags, message, request, db, auto))
        })
    }
    fn import(&mut self, ui: &Desk, req: Request) {
        self.from_db = false;
        self.scan_source = None;
        self.names = req.names;
        {
            let app = self.shared.lock().unwrap();
            let lookup: HashMap<_, _> = app
                .tags
                .iter()
                .map(|t| (t.name.to_ascii_uppercase(), t.name.as_str()))
                .collect();
            for name in &mut self.names {
                if let Some(exact) = lookup.get(&name.to_ascii_uppercase()) {
                    *name = exact.to_string();
                }
            }
        }
        if let Some((a, b)) = req.window {
            set_time(ui, a, b)
        }
        self.page = 0;
        ui.set_filter("".into());
        ui.set_scope(3);
        self.tags(ui);
    }
    fn open(&mut self, ui: &Desk, auto: bool) -> Res {
        ui.set_data_lines(Default::default());
        ui.set_data_info("".into());
        let path = ui.get_dbfile().trim().trim_matches('"').to_string();
        if path.is_empty() {
            return Err("请先选择数据集文件".into());
        }
        self.spawn(ui, "打开数据集", move |_| {
            Ok(ResultData::Database(open_db(path)?, auto))
        })
    }
    fn source(&self, ui: &Desk) -> String {
        if self.from_db {
            self.db.as_ref().unwrap().path.clone()
        } else {
            ui.get_history().to_string()
        }
    }
    fn check_db(&self, ui: &Desk) -> Res {
        if let Some(db) = &self.db {
            if db.path != ui.get_dbfile().trim().trim_matches('"') {
                return Err("数据集路径已变化，请先点击“打开数据集”。".into());
            }
        }
        Ok(())
    }
    fn query(&mut self, ui: &Desk, reset: bool) -> Res {
        if self.from_db {
            self.check_db(ui)?
        }
        let scan = self.scan_source.is_some();
        if scan && self.scan_source.as_deref() != Some(ui.get_single().trim()) {
            return Err("单文件路径已变化，请先重新扫描。".into());
        }
        let names = self.selected()?;
        if names.len() > 16 {
            return Err("趋势图支持 1–16 个点位，请先减少选择。".into());
        }
        let (a, b) = times(ui)?;
        let interval = ui.get_step().trim().to_owned();
        let src = if scan {
            "scan"
        } else if self.from_db {
            "db"
        } else {
            "lgh"
        };
        let path = self.scan_source.clone().unwrap_or_else(|| self.source(ui));
        let fields = HashMap::from([
            ("start".into(), filetime_local(a).replace(' ', "T")),
            ("end".into(), filetime_local(b).replace(' ', "T")),
            ("names".into(), names.join("\n")),
            ("pixels".into(), ui.get_plot_width().max(1000).to_string()),
            ("source".into(), src.into()),
            ("path".into(), path.clone()),
            ("dir".into(), ui.get_history().to_string()),
            (
                "interval".into(),
                if interval.is_empty() {
                    "0".into()
                } else {
                    interval.clone()
                },
            ),
        ]);
        if reset || self.origin.is_none() {
            self.origin = Some((a, b, interval));
        }
        self.plotted_source = path;
        self.last = Instant::now();
        ui.set_data_lines(Default::default());
        ui.set_data_info("".into());
        self.data_page = 0;
        self.data_total = 0;
        ui.set_tab(0);
        ui.set_running(true);
        ui.set_locked(false);
        ui.set_anchor(-1.);
        ui.set_cx(-1.);
        ui.set_cy(-1.);
        ui.set_empty("正在读取历史记录…".into());
        ui.set_graph(Default::default());
        ui.set_caption("".into());
        ui.set_cursor_label("".into());
        ui.set_pens(Default::default());
        ui.set_xlabels(Default::default());
        ui.set_ylabels(Default::default());
        self.spawn(ui, "查询趋势", move |app| {
            trend::query(&fields, &app).map(ResultData::Plot)
        })
    }
    fn redraw(&mut self, ui: &Desk) -> Res {
        self.size = (ui.get_plot_width(), ui.get_plot_height());
        if let Some(p) = &self.plot {
            self.axis = chart::draw(ui, p)?;
        }
        Ok(())
    }
    fn table(&mut self, ui: &Desk) -> Res {
        let page = self.data_page;
        if ui.get_view() == 2 {
            let plot = self.plot.as_ref().ok_or("请先查询趋势")?;
            let mut lines = vec![];
            let list = plot.curves.iter().filter(|c| !c.hidden);
            let count = list.clone().map(|c| c.points.len()).sum::<usize>();
            for (name, t, v) in list
                .flat_map(|c| c.points.iter().map(move |(t, v)| (&c.name, *t, *v)))
                .skip(page * 200)
                .take(200)
            {
                lines.push([
                    name.clone(),
                    chart::stamp(t),
                    v.to_string(),
                    String::new(),
                    String::new(),
                ])
            }
            self.data_total = count;
            ui.set_data_info(format!("{} 个可见绘图点   ·   第 {} 页", count, page + 1).into());
            display_rows(ui, lines);
            return Ok(());
        }
        if !self.from_db {
            return Err("请先打开数据集或切回“数据集点位”。".into());
        }
        self.check_db(ui)?;
        let db = self.db.as_ref().ok_or("请先生成或打开数据集")?;
        let path = db.path.clone();
        let (a, b) = times(ui)?;
        let view = ui.get_view();
        self.spawn(ui, "统计数据集", move |_| {
            let json = dataset_payload(
                &path,
                (page * 200) as u64,
                200,
                (page * 200) as u64,
                Some(a),
                Some(b),
                view == 0,
            )?;
            let data: serde_json::Value = serde_json::from_str(&json).map_err(|e| e.to_string())?;
            let key = if view == 0 { "stats" } else { "rows" };
            let count = data[if view == 0 { "tag_total" } else { "segments" }]
                .as_u64()
                .unwrap_or_default() as usize;
            let mut lines = vec![];
            for r in data[key].as_array().ok_or("数据集无效")? {
                let num = |k: &str| {
                    r[k].as_f64()
                        .map(chart::number)
                        .unwrap_or_else(|| "—".into())
                };
                let tag = r["name"].as_str().unwrap_or("");
                let count = r["count"].to_string();
                lines.push(if view == 0 {
                    [tag.into(), count, num("min"), num("max"), num("avg")]
                } else {
                    [
                        tag.into(),
                        r["time"].as_str().unwrap_or("").into(),
                        r["last_time"].as_str().unwrap_or("").into(),
                        count,
                        num("value"),
                    ]
                });
            }
            Ok(ResultData::Table(
                lines,
                count,
                format!(
                    "{} 条样本  ·  {} 个片段  ·  第 {} / {} 页",
                    data["total"],
                    data["segments"],
                    page + 1,
                    count.div_ceil(200).max(1)
                ),
            ))
        })
    }

    fn finish(&mut self, ui: &Desk, result: Res<ResultData>) -> Res {
        ui.set_busy(false);
        ui.set_running(false);
        if result.is_err() && self.task == "查询趋势" {
            self.plot = None;
            ui.set_empty("未能完成查询，请查看下方提示".into());
        }
        ui.set_status("就绪".into());
        match result? {
            ResultData::Loaded(tags, message, req, db, auto) => {
                self.shared.lock().unwrap().tags = tags;
                self.from_db = false;
                self.scan_source = None;
                self.names.clear();
                ui.set_dictionary(message.as_str().into());
                ui.set_status(message.into());
                if let Some(path) = db {
                    ui.set_dbfile(path.into());
                    return self.open(ui, true);
                }
                if let Some(r) = req {
                    self.import(ui, r);
                    return self.query(ui, true);
                } else {
                    ui.set_scope(0);
                    self.tags(ui)
                }
                ui.set_tab(if auto || self.shared.lock().unwrap().tags.is_empty() {
                    3
                } else {
                    1
                });
            }
            ResultData::Plot(mut p) => {
                ui.set_empty("请检查纵轴上下限".into());
                if let Some(old) = &self.plot {
                    for curve in &mut p.curves {
                        if let Some(prev) = old.curves.iter().find(|c| c.name == curve.name) {
                            curve.hidden = prev.hidden;
                            curve.color = prev.color;
                        }
                    }
                }
                self.plot = Some(p);
                let missing = self
                    .plot
                    .as_ref()
                    .unwrap()
                    .curves
                    .iter()
                    .filter(|c| c.count == 0)
                    .count();
                if missing > 0 {
                    ui.set_status(
                        format!("有 {missing} 条曲线在此时段无样本，请核对标签名及历史目录。")
                            .into(),
                    )
                } else {
                    ui.set_status(format!("查询完成   ·   {}", self.plotted_source).into());
                }
                self.redraw(ui)?;
            }
            ResultData::Database(db, auto) => {
                ui.set_dbfile(db.path.as_str().into());
                ui.set_csv_step(db.step.to_string().into());
                self.shared.lock().unwrap().report.dataset_path = db.path.clone();
                self.db_names = db.names.clone();
                self.from_db = true;
                self.scan_source = None;
                set_time(ui, db.a, db.b);
                self.db = Some(db);
                self.page = 0;
                ui.set_scope(1);
                ui.set_filter("".into());
                self.tags(ui);
                self.data_page = 0;
                ui.set_view(0);
                ui.set_tab(2);
                ui.set_follow(false);
                ui.set_output_note(format!("当前数据集   {}", ui.get_dbfile()).into());
                if auto && self.db_names.len() <= 16 {
                    return self.query(ui, true);
                }
                self.table(ui)?;
            }
            ResultData::Scan(a, b, note) => {
                set_time(ui, a, b);
                ui.set_output_note(note.into());
                self.scan_source = Some(ui.get_single().trim().into());
                self.tally(ui);
                if self.names.len() <= 16 {
                    self.query(ui, true)?
                }
            }
            ResultData::Table(lines, total, info) => {
                self.data_total = total;
                ui.set_data_info(info.into());
                display_rows(ui, lines);
            }
            ResultData::Note(n) => {
                ui.set_output_note(n.as_str().into());
                ui.set_status(n.into())
            }
        }
        Ok(())
    }
    fn action(&mut self, ui: &Desk, cmd: &str) -> Res {
        if cmd == "full" {
            let f = !ui.get_full();
            ui.window().set_fullscreen(f);
            ui.set_full(f);
            return Ok(());
        }
        if cmd == "stop" {
            trend::cancel();
            return Ok(());
        }
        if ui.get_busy() {
            return Ok(());
        }
        if ui.get_tab() != 0 {
            ui.set_follow(false)
        }
        if cmd.starts_with("pick-") {
            let dlg = rfd::FileDialog::new();
            let path = match cmd {
                "pick-db" => dlg
                    .add_filter("SQLite", &["sqlite", "db", "sqlite3"])
                    .pick_file(),
                "pick-single" => dlg.add_filter("LGH", &["lgh"]).pick_file(),
                "pick-points" => dlg.add_filter("运行点表", &["txt", "csv"]).pick_file(),
                _ => dlg.pick_folder(),
            };
            if let Some(p) = path {
                let v = SharedString::from(p.to_string_lossy().as_ref());
                match cmd {
                    "pick-project" => ui.set_project(v),
                    "pick-history" => ui.set_history(v),
                    "pick-points" => ui.set_points(v),
                    "pick-output" => ui.set_output(v),
                    "pick-single" => ui.set_single(v),
                    "pick-db" => {
                        ui.set_dbfile(v);
                        return self.open(ui, true);
                    }
                    _ => (),
                }
            }
            return Ok(());
        }
        match cmd {
            "tab" => {
                if ui.get_tab() == 1 {
                    self.tags(ui)
                }
            }
            "save" => {
                save(ui)?;
                return self.load(ui, false, None);
            }
            "runtime" => {
                self.import(ui, read_request(&ui.get_points())?);
                ui.set_status("已替换为运行点表中的点位".into());
            }
            "import" => {
                if let Some(p) = rfd::FileDialog::new()
                    .add_filter("点表", &["txt", "csv"])
                    .pick_file()
                {
                    self.import(ui, read_request(&p.to_string_lossy())?);
                }
            }
            "save-tags" => {
                let names = self.selected()?;
                if let Some(p) = rfd::FileDialog::new()
                    .set_file_name("selected_tags.csv")
                    .save_file()
                {
                    let app = self.shared.lock().unwrap();
                    let chosen: Vec<_> = names
                        .iter()
                        .map(|n| {
                            app.tags
                                .iter()
                                .find(|t| &t.name == n)
                                .cloned()
                                .unwrap_or(Tag {
                                    name: n.clone(),
                                    comment: String::new(),
                                    kind: String::new(),
                                    logged: false,
                                    event_logged: false,
                                })
                        })
                        .collect();
                    let n = write_tags_csv(&p, &chosen, &names)?;
                    ui.set_status(format!("已保存 {n} 个点位   {}", p.display()).into());
                }
            }
            "project" | "dataset" => {
                self.scan_source = None;
                self.from_db = cmd == "dataset" && self.db.is_some();
                ui.set_filter("".into());
                ui.set_scope(if self.from_db { 1 } else { 0 });
                self.page = 0;
                self.tags(ui);
                if cmd == "dataset" && !self.from_db {
                    return Err("请先打开数据集".into());
                }
            }
            "clear" | "filter" | "select" | "prev" | "next" => {
                match cmd {
                    "clear" => self.chosen_mut().clear(),
                    "select" => {
                        for tag in ui.get_tags().iter() {
                            let n = tag.name.to_string();
                            if !self.chosen().contains(&n) {
                                self.chosen_mut().push(n)
                            }
                        }
                    }
                    "prev" => self.page = self.page.saturating_sub(1),
                    "next" => self.page += 1,
                    _ => self.page = 0,
                }
                self.tags(ui)
            }
            "query" => {
                ui.set_follow(false);
                return self.query(ui, true);
            }
            "redraw" => {
                ui.set_status("纵轴与曲线样式已更新".into());
                self.redraw(ui)?
            }
            "10m" | "1h" | "day" | "前移" | "后移" | "放大" | "缩小" | "复位" | "follow" =>
            {
                let (a, b) = times(ui)?;
                let d = b - a;
                let mid = a + d / 2;
                if cmd != "follow" {
                    ui.set_follow(false)
                }
                let (mut start, mut end) = match cmd {
                    "follow" => {
                        if !ui.get_follow() {
                            return Ok(());
                        }
                        if self.from_db || self.scan_source.is_some() || d > 86400 * SEC {
                            return Err("跟随模式限历史目录，时间窗口最多 24 小时".into());
                        }
                        (now() - d, now())
                    }
                    "day" => {
                        let day = parse_local_datetime(&filetime_local(a).replace(' ', "T"))?.1;
                        let lo = (day * 86400 + EPOCH as i64 - 28800) as u64 * SEC;
                        (lo, lo + 86399 * SEC)
                    }
                    "10m" => (b.saturating_sub(600 * SEC), b),
                    "1h" => (b.saturating_sub(3600 * SEC), b),
                    "前移" => (a.saturating_sub(d / 2), b - d / 2),
                    "后移" => (a + d / 2, b + d / 2),
                    "放大" => (mid - d / 4, mid + d / 4),
                    "缩小" => (mid.saturating_sub(d), mid + d),
                    _ => {
                        let (lo, hi, step) = self.origin.clone().ok_or("尚未查询")?;
                        ui.set_step(step.into());
                        (lo, hi)
                    }
                };
                if self.from_db {
                    let db = self.db.as_ref().unwrap();
                    start = start.max(db.a);
                    end = end.min(db.b)
                }
                if end <= start || end - start < SEC {
                    return Err("已到可查看范围边界".into());
                }
                set_time(ui, start, end);
                if ui.get_tab() == 0 {
                    return self.query(ui, false);
                }
            }
            "use" => {
                let p = self.plot.as_ref().ok_or("请先查询趋势")?;
                let names: Vec<_> = p
                    .curves
                    .iter()
                    .filter(|c| !c.hidden && c.count > 0)
                    .map(|c| c.name.clone())
                    .collect();
                if names.is_empty() {
                    return Err("没有可见样本".into());
                }
                if self.scan_source.is_some() || self.source(ui) != self.plotted_source {
                    return Err("数据源已切换或为单文件预览，请先从目标数据源重新查询。".into());
                }
                set_time(ui, p.start, p.end);
                *self.chosen_mut() = names;
                self.tags(ui);
                ui.set_tab(2);
                ui.set_follow(false);
                ui.set_status("已带入可见曲线及时间范围，请生成数据集或从库内导出。".into());
            }
            "open" => return self.open(ui, false),
            "latest" => ui.set_single(
                latest_lgh_file(&ui.get_history())?
                    .to_string_lossy()
                    .as_ref()
                    .into(),
            ),
            "scan" => {
                let names = self.selected()?;
                self.from_db = false;
                self.scan_source = None;
                self.names = names.clone();
                self.tally(ui);
                let path = ui.get_single().trim().to_owned();
                return self.spawn(ui, "扫描单文件", move |app| {
                    app.lock().unwrap().scan = ScanStatus {
                        path: path.clone(),
                        ..Default::default()
                    };
                    scan_lgh(&path, &names, app.clone())?;
                    let guard = app.lock().unwrap();
                    let scan = &guard.scan;
                    let a = scan
                        .stats
                        .values()
                        .filter_map(|s| s.first)
                        .min()
                        .ok_or("单文件中未找到已选点位")?;
                    let b = scan.stats.values().filter_map(|s| s.last).max().unwrap();
                    Ok(ResultData::Scan(
                        a,
                        b + SEC,
                        format!(
                            "{}   ·   {} 个点位有数据   ·   {} 至 {}",
                            scan.format,
                            scan.stats.len(),
                            filetime_local(a),
                            filetime_local(b)
                        ),
                    ))
                });
            }
            "stats" | "segments" | "samples" => {
                ui.set_view(match cmd {
                    "stats" => 0,
                    "segments" => 1,
                    _ => 2,
                });
                self.data_page = 0;
                ui.set_tab(2);
                ui.set_follow(false);
                ui.set_data_lines(Default::default());
                ui.set_data_info("".into());
                return self.table(ui);
            }
            "data-prev" | "data-next" => {
                if cmd == "data-prev" {
                    self.data_page = self.data_page.saturating_sub(1)
                } else if (self.data_page + 1) * 200 < self.data_total {
                    self.data_page += 1
                }
                return self.table(ui);
            }
            "create" => {
                if self.scan_source.is_some() {
                    return Err("单文件为独立预览。如需按日期制表，请先在点位字典切回“工程字典”，并确认历史目录。".into());
                }
                let names = self.selected()?;
                let start = ui.get_start().replace(' ', "T");
                let end = ui.get_end().replace(' ', "T");
                let (a, first) = parse_local_datetime(start.trim())?;
                let (b, last) = parse_local_datetime(end.trim())?;
                if b <= a {
                    return Err("结束时间必须晚于开始时间".into());
                }
                let dir = ui.get_history().to_string();
                let out = output(ui)?;
                let step = interval(ui)?;
                return self.spawn(ui, "生成数据集", move |app| {
                    let files = report_files(dir.trim(), first, last)?;
                    let request = ReportRequest {
                        start: a,
                        end: b,
                        tags: names,
                        files,
                        interval_secs: step,
                        dataset_dir: out,
                    };
                    let old = app.lock().unwrap().report.dataset_path.clone();
                    app.lock().unwrap().report = ReportStatus::default();
                    if let Err(e) = build_report(&request, app.clone()) {
                        app.lock().unwrap().report.dataset_path = old;
                        return Err(e);
                    }
                    let path = app.lock().unwrap().report.dataset_path.clone();
                    Ok(ResultData::Database(open_db(path)?, false))
                });
            }
            "csv" => {
                self.check_db(ui)?;
                if !self.from_db {
                    return Err("请先生成或打开数据集，再使用库内点位导出。".into());
                }
                let db = self.db.as_ref().unwrap();
                let names = self.selected()?;
                let (a, b) = times(ui)?;
                let step = interval(ui)?;
                let path = db.path.clone();
                let out = output(ui)?;
                if a < db.a || b > db.b {
                    return Err("导出时间应在当前数据集范围内".into());
                }
                return self.spawn(ui, "导出 CSV", move |_| {
                    let (file, count) =
                        export_dataset_csv(&path, &out, &names, step, Some(a), Some(b))?;
                    Ok(ResultData::Note(format!(
                        "已导出 {count} 行   {}",
                        file.display()
                    )))
                });
            }
            _ => (),
        }
        Ok(())
    }
    fn track(&mut self, ui: &Desk, x: f32, y: f32, k: i32) -> Res {
        if ui.get_busy() {
            return Ok(());
        }
        let Some(plot) = self.plot.as_ref() else {
            return Ok(());
        };
        if k == 3 {
            if !ui.get_locked() {
                ui.set_cx(-1.);
                ui.set_cy(-1.);
                chart::pens(ui, plot, None, self.axis)
            }
            return Ok(());
        }
        if k == 1 {
            ui.set_anchor(x)
        }
        if k == 0 && ui.get_locked() && ui.get_anchor() < 0. {
            return Ok(());
        }
        if k == 2 {
            let anchor = ui.get_anchor();
            ui.set_anchor(-1.);
            if anchor >= 0. && (anchor - x).abs() * ui.get_plot_width() as f32 > 7. {
                let at = |v: f32| plot.start + ((plot.end - plot.start) as f64 * v as f64) as u64;
                let a = at(anchor.min(x)) / SEC * SEC;
                let b = at(anchor.max(x)).div_ceil(SEC) * SEC;
                set_time(ui, a, b);
                ui.set_follow(false);
                return self.query(ui, false);
            }
            ui.set_locked(!ui.get_locked());
        }
        ui.set_cx(x);
        ui.set_cy(y);
        chart::pens(ui, plot, Some(x), self.axis);
        Ok(())
    }
}

pub fn run() -> Result<(), slint::PlatformError> {
    let ui = Desk::new()?;
    let (project, history, points, dir) = load_config();
    ui.set_project(project.into());
    ui.set_history(history.into());
    ui.set_points(points.into());
    ui.set_output(dir.into());
    if ui.get_output().trim().is_empty() {
        // If Windows cannot provide a default, the settings field stays editable.
        let _ = output(&ui);
    }
    set_time(&ui, now() - 3600 * SEC, now());
    ui.set_tab(3);
    let (tx, rx) = mpsc::channel();
    let state = Rc::new(RefCell::new(State {
        shared: Arc::new(Mutex::new(AppState::default())),
        tx,
        names: vec![],
        db_names: vec![],
        db: None,
        from_db: false,
        scan_source: None,
        page: 0,
        data_page: 0,
        data_total: 0,
        plot: None,
        plotted_source: String::new(),
        origin: None,
        axis: (0., 1.),
        size: (0, 0),
        last: Instant::now(),
        task: String::new(),
    }));
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    let db = args
        .iter()
        .find(|v| v.to_lowercase().ends_with(".sqlite"))
        .cloned();
    let exe = std::env::current_exe().ok();
    let auto = args.iter().any(|v| v == "--trend")
        || exe
            .as_ref()
            .and_then(|p| p.file_name())
            .is_some_and(|n| n.eq_ignore_ascii_case("trend.exe"));
    if ui.get_points().trim().is_empty() {
        if let Some(dir) = exe.as_ref().and_then(|p| p.parent()) {
            ui.set_points(
                dir.join("Runtime")
                    .join("request_points.txt")
                    .to_string_lossy()
                    .as_ref()
                    .into(),
            );
        }
    }
    let weak = ui.as_weak();
    let s = state.clone();
    ui.on_action(move |cmd| {
        let ui = weak.unwrap();
        if let Ok(mut state) = s.try_borrow_mut() {
            if let Err(e) = state.action(&ui, &cmd) {
                fail(&ui, e)
            }
        }
    });
    let weak = ui.as_weak();
    let s = state.clone();
    ui.on_toggle(move |idx| {
        let ui = weak.unwrap();
        if ui.get_busy() {
            return;
        }
        if let Some(mut row) = ui.get_tags().row_data(idx as usize) {
            let mut state = s.borrow_mut();
            let n = row.name.to_string();
            if let Some(i) = state.chosen().iter().position(|v| v == &n) {
                state.chosen_mut().remove(i);
                row.active = false
            } else {
                state.chosen_mut().push(n);
                row.active = true
            }
            ui.get_tags().set_row_data(idx as usize, row);
            state.tally(&ui);
            if ui.get_scope() == 3 {
                state.tags(&ui)
            }
        }
    });
    let weak = ui.as_weak();
    let s = state.clone();
    ui.on_pen_action(move |i, change| {
        let ui = weak.unwrap();
        if ui.get_busy() {
            return;
        }
        let mut state = s.borrow_mut();
        if let Some(p) = &mut state.plot {
            if let Some(c) = p.curves.get_mut(i as usize) {
                if change {
                    c.color = (c.color + 1) % 16
                } else {
                    c.hidden = !c.hidden
                }
            }
            if let Err(e) = state.redraw(&ui) {
                fail(&ui, e)
            }
        }
    });
    let weak = ui.as_weak();
    let s = state.clone();
    ui.on_track(move |x, y, k| {
        let ui = weak.unwrap();
        if let Ok(mut state) = s.try_borrow_mut() {
            if let Err(e) = state.track(&ui, x, y, k) {
                fail(&ui, e)
            }
        }
    });
    let weak = ui.as_weak();
    ui.window().on_close_requested(move || {
        let ui = weak.unwrap();
        if ui.get_busy() && !ui.get_running() {
            ui.set_status("任务执行中，请等待写入或读取完成后关闭。".into());
            slint::CloseRequestResponse::KeepWindowShown
        } else {
            trend::cancel();
            slint::CloseRequestResponse::HideWindow
        }
    });
    let weak = ui.as_weak();
    let s = state.clone();
    let timer = Timer::default();
    timer.start(TimerMode::Repeated, Duration::from_millis(120), move || {
        let ui = weak.unwrap();
        let Ok(mut state) = s.try_borrow_mut() else {
            return;
        };
        if let Ok(result) = rx.try_recv() {
            if let Err(e) = state.finish(&ui, result) {
                fail(&ui, e)
            }
        }
        if ui.get_busy() {
            if ui.get_running() {
                ui.set_status(format!("正在读取趋势   ·   {}%", trend::percent()).into())
            } else if state.task == "生成数据集" {
                let app = state.shared.lock().unwrap();
                let r = &app.report;
                ui.set_status(
                    format!(
                        "{}  {}%    {}",
                        r.phase,
                        r.bytes_done * 100 / r.bytes_total.max(1),
                        r.message
                    )
                    .into(),
                );
            }
        } else if ui.get_tab() == 0 {
            if state.size != (ui.get_plot_width(), ui.get_plot_height()) {
                if let Err(e) = state.redraw(&ui) {
                    fail(&ui, e)
                }
            }
            if ui.get_follow() && state.last.elapsed() >= Duration::from_secs(30) {
                if let Err(e) = state.action(&ui, "follow") {
                    fail(&ui, e)
                }
            }
        }
    });
    state.borrow_mut().load(&ui, auto, db).unwrap();
    #[cfg(feature = "ui-test")]
    let _test = std::env::var_os("LGH_UI_SMOKE").map(|_| crate::smoke::test_window(&ui));
    ui.run()
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pens_from_intouch() {
        let r = parse_request("@START=1788192000\r\n@LENGTH=120\r\nTAGname\nA\n\nB\nA\nEND\nOLD")
            .unwrap();
        assert_eq!(r.names, ["A", "B"]);
        assert_eq!(parse_request("Ab\naB\nEND").unwrap().names, ["Ab"]);
        let (a, b) = r.window.unwrap();
        assert_eq!(filetime_local(a), "2026-09-01 00:00:00");
        assert_eq!(filetime_local(b), "2026-09-01 00:02:00");
        assert!(parse_request("@START=1788192000\n@LENGTH=120\nA").is_err());
        assert!(parse_request("TAGname\nEND\nA").is_err());
        assert_eq!(
            parse_request("\u{feff}TAGname\n\"TEST\",comment\n#END\nx")
                .unwrap()
                .names,
            ["TEST"]
        );
    }
}
