use super::{
    filetime_local,
    trend::{Plot, Series},
    ui::{Desk, Pen, Tick},
};
use slint::{Color, Image, ModelRc, Rgba8Pixel, SharedPixelBuffer, VecModel};
use tiny_skia::{Paint, PathBuilder, Pixmap, Stroke, StrokeDash, Transform};

const PALETTE: [u32; 16] = [
    0x50dfc6, 0xffb459, 0x69aefc, 0xf886bc, 0xb2e373, 0xca9dff, 0xfd7c71, 0xf1eb75, 0x72deff,
    0xf7966e, 0x71efa0, 0xc0b5fd, 0xf9dfac, 0x82a6ff, 0xd7f58e, 0xffa1ec,
];
pub fn model<T: 'static + Clone>(v: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(v))
}
pub fn number(x: f64) -> String {
    if x == 0. {
        return "0".into();
    }
    if x.abs() < 0.0001 || x.abs() >= 1e8 {
        return format!("{x:.4e}");
    }
    format!("{x:.6}")
        .trim_end_matches('0')
        .trim_end_matches('.')
        .into()
}
pub fn stamp(t: u64) -> String {
    format!("{}.{:03}", filetime_local(t), t / 10000 % 1000)
}
fn nearest(c: &Series, t: u64) -> Option<(String, String)> {
    let p = &c.points;
    if c.hidden || p.is_empty() {
        return None;
    }
    let mut i = p.partition_point(|s| s.0 < t);
    if i > 0 && (i == p.len() || t - p[i - 1].0 <= p[i].0 - t) {
        i -= 1
    }
    let ts = p[i].0;
    while i > 0 && p[i - 1].0 == ts {
        i -= 1;
    }
    let v = p[i..]
        .iter()
        .take_while(|s| s.0 == ts)
        .map(|s| number(s.1))
        .collect::<Vec<_>>()
        .join(" → ");
    Some((v, stamp(ts)))
}
pub fn pens(ui: &Desk, plot: &Plot, frac: Option<f32>, range: (f64, f64)) {
    let t =
        plot.start + ((plot.end - plot.start) as f64 * frac.unwrap_or(1.) as f64).round() as u64;
    let label = if frac.is_some() {
        format!(
            "{}  {}   Y {}",
            if ui.get_locked() { "锁定" } else { "光标" },
            stamp(t),
            number(range.1 - (range.1 - range.0) * ui.get_cy() as f64)
        )
    } else {
        format!(
            "{}   至   {}",
            filetime_local(plot.start),
            filetime_local(plot.end)
        )
    };
    ui.set_cursor_label(label.into());
    ui.set_pens(model(
        plot.curves
            .iter()
            .map(|c| {
                let (reading, time) = nearest(c, t).unwrap_or(("—".to_string(), "—".to_string()));
                let val = |x| {
                    if c.count == 0 {
                        "—".to_string()
                    } else {
                        number(x)
                    }
                };
                Pen {
                    name: c.name.as_str().into(),
                    note: format!("{}  {}", c.comment, c.kind).trim().into(),
                    active: !c.hidden,
                    shade: Color::from_argb_encoded(0xff000000 | PALETTE[c.color % 16]),
                    reading: reading.into(),
                    stamp: time.into(),
                    low: val(c.min).into(),
                    high: val(c.max).into(),
                    mean: val(c.mean).into(),
                    count: c.count.to_string().into(),
                }
            })
            .collect(),
    ));
}
fn scale(min: f64, max: f64, lower: &str, upper: &str) -> Result<(f64, f64, f64), String> {
    let pad = if max > min {
        (max - min) * 0.08
    } else {
        (min.abs() * 0.05).max(1.)
    };
    let mut lo = if lower.trim().is_empty() {
        min - pad
    } else {
        lower.trim().parse().map_err(|_| "下限需要数字")?
    };
    let mut hi = if upper.trim().is_empty() {
        max + pad
    } else {
        upper.trim().parse().map_err(|_| "上限需要数字")?
    };
    if hi <= lo || !(hi - lo).is_finite() {
        return Err("纵轴范围无效，上限必须大于下限".into());
    }
    let target = (hi - lo) / 7.;
    let base = 10f64.powf(target.log10().floor());
    let gap = [1., 2., 2.5, 5., 10.]
        .into_iter()
        .find(|n| n * base >= target)
        .unwrap_or(10.)
        * base;
    if lower.trim().is_empty() {
        lo = (lo / gap).floor() * gap
    }
    if upper.trim().is_empty() {
        hi = (hi / gap).ceil() * gap
    }
    if !(hi - lo).is_finite() || gap <= 0. {
        return Err("数值范围过大或过小".into());
    }
    Ok((lo, hi, gap))
}
fn stroke(pix: &mut Pixmap, path: PathBuilder, col: u32, weight: f32, dashed: bool) {
    if let Some(path) = path.finish() {
        let mut paint = Paint::default();
        paint.set_color_rgba8((col >> 16) as u8, (col >> 8) as u8, col as u8, 255);
        paint.anti_alias = weight > 1.;
        let mut pen = Stroke {
            width: weight,
            ..Default::default()
        };
        if dashed {
            pen.dash = StrokeDash::new(vec![7., 4.], 0.)
        }
        pix.stroke_path(&path, &paint, &pen, Transform::identity(), None)
    }
}
pub fn draw(ui: &Desk, p: &Plot) -> Result<(f64, f64), String> {
    let w = ui.get_plot_width().clamp(100, 8192) as u32;
    let h = ui.get_plot_height().clamp(80, 4096) as u32;
    let mut surface = Pixmap::new(w, h).ok_or("无法创建绘图缓冲")?;
    surface.fill(tiny_skia::Color::from_rgba8(16, 36, 50, 255));
    let visible: Vec<_> = p
        .curves
        .iter()
        .filter(|c| !c.hidden && c.count > 0)
        .collect();
    let (min, max) = if visible.is_empty() {
        (0., 1.)
    } else {
        (
            visible.iter().map(|c| c.min).fold(f64::INFINITY, f64::min),
            visible
                .iter()
                .map(|c| c.max)
                .fold(f64::NEG_INFINITY, f64::max),
        )
    };
    let (lo, hi, gap) = scale(min, max, &ui.get_ymin(), &ui.get_ymax())?;
    let width = (w - 1) as f32;
    let height = (h - 1) as f32;
    let span = p.end - p.start;
    let x = |ts: u64| ((ts - p.start) as f64 / span as f64) as f32 * width;
    let y = |v: f64| ((hi - v) / (hi - lo)).clamp(-100., 101.) as f32 * height;
    let mut grid = PathBuilder::new();
    let mut levels = vec![lo];
    for i in 1..=14 {
        let v = ((lo / gap).floor() + i as f64) * gap;
        if v > lo + gap * 0.55 && v < hi - gap * 0.55 {
            levels.push(v)
        }
    }
    levels.push(hi);
    let mut yl = vec![];
    for n in levels {
        let pos = y(n);
        grid.move_to(0., pos);
        grid.line_to(width, pos);
        yl.push(Tick {
            pos: pos / height,
            label: number(n).into(),
        })
    }
    let wanted = span / (w / 120).max(1) as u64;
    let step = [
        1u64, 2, 5, 10, 15, 30, 60, 120, 300, 600, 900, 1800, 3600, 7200, 10800, 21600, 43200,
        86400, 172800, 604800,
    ]
    .into_iter()
    .map(|v| v * 10_000_000)
    .find(|v| *v >= wanted)
    .unwrap_or(wanted.max(1));
    let mut ticks = vec![p.start];
    let offset = 28800 * 10_000_000;
    let mut at = ((p.start + offset) / step + 1) * step - offset;
    while at < p.end {
        if at - p.start > step * 2 / 3 && p.end - at > step * 2 / 3 {
            ticks.push(at)
        }
        at += step;
    }
    ticks.push(p.end);
    let mut xl = vec![];
    for ts in ticks {
        let pos = x(ts);
        grid.move_to(pos, 0.);
        grid.line_to(pos, height);
        let text = filetime_local(ts);
        xl.push(Tick {
            pos: pos / width,
            label: format!("{}\n{}", &text[11..], &text[..10]).into(),
        })
    }
    stroke(&mut surface, grid, 0x2c4656, 1., false);
    for (i, c) in visible.iter().enumerate() {
        let col = PALETTE[c.color % 16];
        let mut path = PathBuilder::new();
        let mut prev = None;
        let dots = ui.get_style_idx() == 2 || c.points.len() < w as usize / 15;
        let mut marks = PathBuilder::new();
        for &(t, v) in &c.points {
            let (px, py) = (x(t), y(v));
            if let Some(last) = prev {
                if ui.get_style_idx() == 0 {
                    path.line_to(px, last)
                }
                path.line_to(px, py)
            } else {
                path.move_to(px, py)
            }
            prev = Some(py);
            if dots {
                marks.move_to(px - 1.8, py);
                marks.line_to(px + 1.8, py)
            }
        }
        if ui.get_style_idx() != 2 {
            stroke(&mut surface, path, col, 1.8, i % 2 == 1)
        }
        if dots {
            stroke(&mut surface, marks, col, 3.6, false)
        }
    }
    let buffer = SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(surface.data(), w, h);
    ui.set_graph(Image::from_rgba8(buffer));
    ui.set_xlabels(model(xl));
    ui.set_ylabels(model(yl));
    ui.set_empty(
        if visible.is_empty() {
            "没有可见样本，请检查时间范围和曲线勾选状态"
        } else {
            ""
        }
        .into(),
    );
    ui.set_caption(p.caption.as_str().into());
    if min < lo || max > hi {
        ui.set_status("部分样本超出当前纵轴范围，点击“自动”可查看全部。".into());
    }
    pens(
        ui,
        p,
        if ui.get_cx() >= 0. {
            Some(ui.get_cx())
        } else {
            None
        },
        (lo, hi),
    );
    Ok((lo, hi))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn duplicate_times() {
        let c = Series {
            points: vec![(100, 7.), (100, 6.), (200, 5.)],
            ..Default::default()
        };
        assert_eq!(nearest(&c, 120).unwrap().0, "7 → 6");
        assert!(scale(0., 1., "9", "3").is_err())
    }
}
