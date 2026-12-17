use crate::ui::Desk;
use slint::{ComponentHandle, Model, Timer, TimerMode};
use std::{fs, io::Write, time::Duration};
pub fn test_window(ui: &Desk) -> Timer {
    let timer = Timer::default();
    let weak = ui.as_weak();
    let mut step = 0;
    let root = crate::app_data_dir();
    fs::create_dir_all(&root).unwrap();
    let mut log = fs::File::create(root.join("smoke.log")).unwrap();
    let real = std::env::args().any(|v| v == "--real");
    let demo = std::env::args().any(|v| v.ends_with(".sqlite"));
    let layout = std::env::args().any(|v| v == "--layout-test");
    timer.start(
        TimerMode::Repeated,
        Duration::from_millis(if layout { 145 } else { 520 }),
        move || {
            let ui = weak.unwrap();
            if ui.get_busy() {
                return;
            }
            let action = |a: &str| ui.invoke_action(a.into());
            let snap = |name: &str| {
                let b = ui.window().take_snapshot().unwrap();
                let size = tiny_skia::IntSize::from_wh(b.width(), b.height()).unwrap();
                let pix = tiny_skia::Pixmap::from_vec(b.as_bytes().to_vec(), size).unwrap();
                pix.save_png(root.join(format!("{name}.png"))).unwrap();
            };
            writeln!(
                log,
                "{step} {} {} / {} / {} / {} / {}",
                ui.get_tab(),
                ui.get_status(),
                ui.get_caption(),
                ui.get_data_info(),
                ui.get_start(),
                ui.get_end()
            )
            .unwrap();
            for p in ui.get_pens().iter() {
                writeln!(
                    log,
                    "{} {} {} {} {}",
                    p.name, p.low, p.high, p.mean, p.count
                )
                .unwrap();
            }
            if layout || std::env::args().any(|v| v == "--about-test") {
                use slint::platform::{PointerEventButton, WindowEvent};
                let click = |x: f32| {
                    let position = slint::LogicalPosition::new(x, 27.);
                    let button = PointerEventButton::Left;
                    ui.window()
                        .dispatch_event(WindowEvent::PointerMoved { position });
                    ui.window()
                        .dispatch_event(WindowEvent::PointerPressed { position, button });
                    ui.window()
                        .dispatch_event(WindowEvent::PointerReleased { position, button });
                };
                writeln!(
                    log,
                    "size {:?} plot {} {}",
                    ui.window().size(),
                    ui.get_plot_width(),
                    ui.get_plot_height()
                )
                .unwrap();
                if layout {
                    // Each directed pair of distinct tabs occurs exactly once per pass.
                    let tabs = [
                        0usize, 1, 0, 2, 0, 3, 0, 4, 1, 2, 1, 3, 1, 4, 2, 3, 2, 4, 3, 4, 0,
                    ];
                    let mode = step / tabs.len();
                    let idx = step % tabs.len();
                    let tab = tabs[idx];
                    let window = ui.window();
                    writeln!(
                        log,
                        "NAV {mode} {idx} {} {} {} {} {} {} {} {} {}",
                        ui.get_tab(),
                        window.size().width,
                        window.size().height,
                        ui.get_plot_width(),
                        ui.get_plot_height(),
                        window.is_maximized(),
                        window.is_fullscreen(),
                        ui.get_action_clearance(),
                        ui.get_pens().row_count()
                    )
                    .unwrap();
                    if !tabs[..idx].contains(&tab)
                        && (mode == 1 || std::env::var_os("LGH_LAYOUT_ALL").is_some())
                    {
                        snap(&format!("layout-{mode}-{tab}"))
                    }
                    if idx + 1 < tabs.len() {
                        click([279., 362., 450., 540., 610.][tabs[idx + 1]]);
                        if idx == 2 {
                            action("stats");
                        }
                    } else {
                        match mode {
                            0 => window.set_size(slint::LogicalSize::new(1040., 680.)),
                            1 => window.set_maximized(true),
                            2 => window.set_maximized(false),
                            3 => action("full"),
                            4 => action("full"),
                            _ => {
                                slint::quit_event_loop().unwrap();
                                return;
                            }
                        }
                    }
                    step += 1;
                    return;
                }
                match step {
                    0 => {
                        snap("before");
                        click(610.)
                    }
                    1 => {
                        snap("about");
                        click(279.)
                    }
                    2 => {
                        snap("after");
                        ui.window().set_size(slint::LogicalSize::new(1040., 680.));
                    }
                    3 => click(610.),
                    4 => {
                        snap("small-about");
                        click(540.)
                    }
                    5 => {
                        snap("settings");
                        click(610.)
                    }
                    6 => action("full"),
                    7 => {
                        snap("full-about");
                        action("full");
                        click(279.)
                    }
                    _ => {
                        snap("restored");
                        slint::quit_event_loop().unwrap();
                    }
                }
                step += 1;
                return;
            }
            if std::env::args().any(|v| v == "--large" || v == "--plain") {
                writeln!(
                    log,
                    "{} {} {}",
                    ui.get_page_count(),
                    ui.get_scope(),
                    ui.get_tally()
                )
                .unwrap();
                snap("entry");
                slint::quit_event_loop().unwrap();
                return;
            }
            if step == 0 && ui.get_pens().row_count() == 0 {
                snap("failed");
                slint::quit_event_loop().unwrap();
                return;
            }
            match step {
                0 => {
                    snap("trend");
                    ui.set_style_idx(1);
                    action("redraw");
                    ui.invoke_track(0.50375, 0.25, 1);
                    ui.invoke_track(0.50375, 0.25, 2);
                }
                1 => {
                    snap("cursor");
                    ui.invoke_track(0.40, 0.3, 1);
                    ui.invoke_track(0.60, 0.4, 2);
                }
                2 => {
                    snap("zoom");
                    action("复位");
                }
                3 => {
                    ui.set_tab(1);
                    if !demo {
                        action("project")
                    }
                }
                4 => {
                    snap("tags");
                    ui.set_tab(3);
                }
                5 => {
                    snap("settings");
                    ui.set_tab(0);
                    action("samples");
                }
                6 => {
                    snap("samples");
                    if real {
                        ui.set_tab(0);
                        action("day")
                    } else if demo {
                        action("stats")
                    } else {
                        ui.set_csv_step("10".into());
                        action("create")
                    }
                }
                7 if real => {
                    snap("day");
                    action("latest");
                    action("scan")
                }
                8 if real => action("放大"),
                9 if real => {
                    slint::quit_event_loop().unwrap();
                }
                7 => {
                    snap("stats");
                    for l in ui.get_data_lines().iter().take(5) {
                        writeln!(log, "{} {} {} {} {}", l.a, l.b, l.c, l.d, l.e).unwrap();
                    }
                    action("segments")
                }
                8 => {
                    snap("segments");
                    action("query")
                }
                9 => {
                    action("use");
                    ui.set_csv_step("10".into());
                    action("csv")
                }
                10 => {
                    ui.set_tab(0);
                    ui.invoke_pen_action(0, false);
                    action("full");
                }
                11 => {
                    snap("full");
                    action("full");
                    ui.window().set_size(slint::LogicalSize::new(1040., 680.));
                }
                12 => {
                    snap("small");
                    ui.set_start("2026-09-01 23:59:51".into());
                    ui.set_end("2026-09-01 23:59:59".into());
                    action("stats");
                }
                _ => {
                    for l in ui.get_data_lines().iter().take(5) {
                        writeln!(log, "{} {} {} {} {}", l.a, l.b, l.c, l.d, l.e).unwrap();
                    }
                    slint::quit_event_loop().unwrap();
                }
            }
            step += 1;
        },
    );
    timer
}
