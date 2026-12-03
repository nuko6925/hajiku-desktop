//! Hajiku のオンスクリーンキーボード。
//!
//!   hajiku-osk                 起動 (もう起動していれば閉じる。ショートカットに割り当てて出し入れできる)
//!   hajiku-osk --dark|--light  配色 (既定はデスクトップの設定から)
//!   hajiku-osk --zoom 1.25     大きさ
//!   hajiku-osk --overlay       画面の下に場所を取らず、窓の上に重ねる
//!   hajiku-osk --margin N      画面の下端からの距離 (px)
//!   hajiku-osk --render FILE   画面に出さず PNG に描く (確認用)
//!
//! 入力は fcitx5 の Hajiku が受け取る (このプログラムは入力欄に直接は書かない)

mod server;
mod text;
mod ui;
#[cfg(target_os = "linux")]
mod wayland;

use hajiku::osk_ipc::OskSnapshot;

#[derive(Clone, Debug)]
pub struct Options {
    pub dark: Option<bool>,
    pub zoom: f32,
    pub overlay: bool,
    pub margin_bottom: i32,
    pub render: Option<String>,
}

fn parse_args() -> Options {
    let mut o = Options { dark: None, zoom: 1.0, overlay: false, margin_bottom: 0, render: None };
    let mut it = std::env::args().skip(1);
    while let Some(a) = it.next() {
        match a.as_str() {
            "--dark" => o.dark = Some(true),
            "--light" => o.dark = Some(false),
            "--overlay" => o.overlay = true,
            "--zoom" => o.zoom = it.next().and_then(|v| v.parse().ok()).unwrap_or(1.0f32).clamp(0.5, 3.0),
            "--margin" => o.margin_bottom = it.next().and_then(|v| v.parse().ok()).unwrap_or(0),
            "--render" => o.render = it.next(),
            "-h" | "--help" => {
                println!("{}", include_str!("main.rs").lines().take(11).map(|l| l.trim_start_matches("//!")).collect::<Vec<_>>().join("\n"));
                std::process::exit(0);
            }
            _ => eprintln!("不明な引数: {a}"),
        }
    }
    o
}

/// デスクトップが暗い配色か (KDE の kdeglobals / GNOME の color-scheme)
fn system_dark() -> bool {
    if let Some(home) = std::env::var_os("HOME") {
        let cfg = std::env::var_os("XDG_CONFIG_HOME")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| std::path::PathBuf::from(&home).join(".config"));
        if let Ok(s) = std::fs::read_to_string(cfg.join("kdeglobals")) {
            let mut in_window = false;
            for line in s.lines() {
                let l = line.trim();
                if l.starts_with('[') {
                    in_window = l == "[Colors:Window]";
                } else if in_window {
                    if let Some(v) = l.strip_prefix("BackgroundNormal=") {
                        let c: Vec<f32> = v.split(',').filter_map(|x| x.trim().parse().ok()).collect();
                        if c.len() >= 3 {
                            return 0.299 * c[0] + 0.587 * c[1] + 0.114 * c[2] < 128.0;
                        }
                    }
                }
            }
        }
    }
    if let Ok(out) = std::process::Command::new("gsettings").args(["get", "org.gnome.desktop.interface", "color-scheme"]).output() {
        return String::from_utf8_lossy(&out.stdout).contains("dark");
    }
    false
}

fn main() {
    let opts = parse_args();
    let dark = opts.dark.unwrap_or_else(system_dark);
    let mut ui = ui::Ui::new(ui::Theme::new(dark));

    if let Some(path) = &opts.render {
        render_png(&mut ui, path, &opts);
        return;
    }

    let server = match server::Server::bind() {
        Ok(server::Bind::Ok(s)) => s,
        Ok(server::Bind::ToggledOff) => return,
        Err(e) => {
            eprintln!("待ち受けを作れません: {e}");
            std::process::exit(1);
        }
    };
    #[cfg(target_os = "linux")]
    if let Err(e) = wayland::run(opts, server, ui) {
        eprintln!("{e}");
        std::process::exit(1);
    }
}

/// 確認用: 候補と入力中の状態をいくつか入れて PNG に描く
fn render_png(ui: &mut ui::Ui, path: &str, opts: &Options) {
    let demo = std::env::var("HAJIKU_OSK_DEMO").unwrap_or_default();
    ui.set_connected(true);
    let mut snap = OskSnapshot { active: true, selected: -1, ..Default::default() };
    match demo.as_str() {
        "qwerty" => snap.mode = 3,
        "num" => snap.mode = 2,
        _ => {
            snap.composing = true;
            snap.modifiable = true;
            snap.cycle_enabled = true;
            snap.cursor_next = true;
            snap.candidates = if demo == "neko" {
                ["猫", "ネコ", "根子", "🐱", "🐾", "😸", "(ΦωΦ)"].map(String::from).to_vec()
            } else {
                ["今日は", "今日", "京は", "きょうは", "12/3", "教派", "凶は", "共は"].map(String::from).to_vec()
            };
            snap.selected = if demo == "select" { 1 } else { -1 };
        }
    }
    ui.set_snapshot(snap);
    let _ = ui.take_actions();
    let mut text = text::Text::new();
    if demo == "emoji" {
        ui.debug_open_emoji();
    }
    if demo == "guide" || demo == "flick" {
        // あ キーを押して上へフリック / 長押し
        ui.debug_press(8, demo == "guide");
    }
    let (w, h) = ui.size();
    let s = opts.zoom * 2.0;
    let mut pix = tiny_skia::Pixmap::new((w * s) as u32, (h * s) as u32).unwrap();
    ui.render(&mut pix, &mut text, s);
    pix.save_png(path).unwrap();
}
