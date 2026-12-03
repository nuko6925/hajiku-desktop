//! 文字の描画 (cosmic-text でシェーピング・フォントの代替・カラー絵文字 → tiny-skia の画像)。
//! 同じ (文字列, 大きさ, 色) は描いた画像を使い回す

use cosmic_text::{Attrs, Buffer, Color as CColor, Family, FontSystem, Metrics, Shaping, SwashCache};
use std::collections::HashMap;
use std::rc::Rc;
use tiny_skia::{Pixmap, PixmapPaint, PremultipliedColorU8, Transform};

pub struct TextImage {
    pub pix: Option<Pixmap>,
    /// 文字の送り幅 (px)
    pub advance: f32,
    pub height: f32,
}

pub struct Text {
    /// カラー絵文字のフォント (fc-match emoji)。絵文字を含む文字列はこれを先に使う
    emoji_family: Option<String>,
    fs: FontSystem,
    swash: SwashCache,
    cache: HashMap<(String, u32, u32), Rc<TextImage>>,
}

impl Text {
    pub fn new() -> Text {
        let mut fs = FontSystem::new_with_locale_and_db("ja-JP".into(), {
            let mut db = cosmic_text::fontdb::Database::new();
            db.load_system_fonts();
            db
        });
        // 日本語のフォントを既定に
        if let Some(name) = ja_family(&fs) {
            fs.db_mut().set_sans_serif_family(name);
        }
        let emoji_family = emoji_family(&fs);
        Text { emoji_family, fs, swash: SwashCache::new(), cache: HashMap::new() }
    }

    /// 文字列の幅 (px)
    pub fn width(&mut self, s: &str, size: f32) -> f32 {
        self.image(s, size, 0xFF000000).advance
    }

    /// size: 文字の大きさ (px)。color: 0xAARRGGBB
    pub fn image(&mut self, s: &str, size: f32, color: u32) -> Rc<TextImage> {
        let key = (s.to_owned(), (size * 8.0) as u32, color);
        if let Some(i) = self.cache.get(&key) {
            return i.clone();
        }
        if self.cache.len() > 3000 {
            self.cache.clear();
        }
        let img = Rc::new(self.render(s, size, color));
        self.cache.insert(key, img.clone());
        img
    }

    fn render(&mut self, s: &str, size: f32, color: u32) -> TextImage {
        let lh = (size * 1.3).ceil();
        let mut buf = Buffer::new(&mut self.fs, Metrics::new(size, lh));
        buf.set_size(&mut self.fs, None, None);
        // 絵文字は白黒の字形を持つフォントに取られないよう、カラー絵文字のフォントを先に
        let family = match &self.emoji_family {
            Some(f) if s.chars().any(is_emoji) => Family::Name(f.as_str()),
            _ => Family::SansSerif,
        };
        buf.set_text(&mut self.fs, s, Attrs::new().family(family), Shaping::Advanced);
        buf.shape_until_scroll(&mut self.fs, false);
        let advance = buf.layout_runs().map(|r| r.line_w).fold(0.0f32, f32::max);
        let (w, h) = ((advance.ceil() as u32 + 4).max(1), lh as u32 + 4);
        let Some(mut pix) = Pixmap::new(w, h) else { return TextImage { pix: None, advance, height: lh } };
        let (a, r, g, b) = ((color >> 24) as u8, (color >> 16) as u8, (color >> 8) as u8, color as u8);
        let pw = w as i32;
        let ph = h as i32;
        {
            let px = pix.pixels_mut();
            buf.draw(&mut self.fs, &mut self.swash, CColor::rgba(r, g, b, a), |x, y, gw, gh, c| {
                let (x, y) = (x + 2, y + 2);
                let sa = c.a() as u32;
                if sa == 0 {
                    return;
                }
                for yy in y.max(0)..(y + gh as i32).min(ph) {
                    for xx in x.max(0)..(x + gw as i32).min(pw) {
                        let d = &mut px[(yy * pw + xx) as usize];
                        // source-over (d は乗算済み)
                        let inv = 255 - sa;
                        let blend = |s: u8, d: u8| ((s as u32 * sa + d as u32 * inv) / 255) as u8;
                        let na = (sa + d.alpha() as u32 * inv / 255) as u8;
                        let nr = blend(c.r(), d.red()).min(na);
                        let ng = blend(c.g(), d.green()).min(na);
                        let nb = blend(c.b(), d.blue()).min(na);
                        if let Some(p) = PremultipliedColorU8::from_rgba(nr, ng, nb, na) {
                            *d = p;
                        }
                    }
                }
            });
        }
        TextImage { pix: Some(pix), advance, height: lh }
    }

    /// 左端 x、縦の中心 cy に描く (px)
    pub fn draw_left(&mut self, target: &mut Pixmap, s: &str, x: f32, cy: f32, size: f32, color: u32) {
        let img = self.image(s, size, color);
        if let Some(p) = &img.pix {
            let x = (x - 2.0).round() as i32;
            let y = (cy - img.height / 2.0 - 2.0).round() as i32;
            target.draw_pixmap(x, y, p.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
        }
    }

    /// (cx, cy) を中心に描く (px)
    pub fn draw_centered(&mut self, target: &mut Pixmap, s: &str, cx: f32, cy: f32, size: f32, color: u32) {
        let img = self.image(s, size, color);
        if let Some(p) = &img.pix {
            let x = (cx - img.advance / 2.0 - 2.0).round() as i32;
            let y = (cy - img.height / 2.0 - 2.0).round() as i32;
            target.draw_pixmap(x, y, p.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
        }
    }
}

fn is_emoji(c: char) -> bool {
    let u = c as u32;
    (0x1F000..=0x1FAFF).contains(&u) || (0x2600..=0x27BF).contains(&u) || u == 0xFE0F || (0x2B00..=0x2BFF).contains(&u)
}

fn has_family(fs: &FontSystem, name: &str) -> bool {
    fs.db().faces().any(|f| f.families.iter().any(|(n, _)| n == name))
}

/// Linux: fc-match で sans-serif:lang=ja を聞く / Windows: Yu Gothic UI など
fn ja_family(fs: &FontSystem) -> Option<String> {
    #[cfg(unix)]
    if let Some(n) = fc_match("sans-serif:lang=ja") {
        return Some(n);
    }
    ["Yu Gothic UI", "Yu Gothic", "Meiryo UI", "Meiryo", "MS UI Gothic", "Noto Sans CJK JP", "Noto Sans JP"]
        .into_iter()
        .find(|n| has_family(fs, n))
        .map(String::from)
}

fn emoji_family(fs: &FontSystem) -> Option<String> {
    #[cfg(unix)]
    if let Some(n) = fc_match("emoji:color=true").filter(|f| f.to_lowercase().contains("emoji")) {
        return Some(n);
    }
    ["Segoe UI Emoji", "Noto Color Emoji", "Apple Color Emoji"].into_iter().find(|n| has_family(fs, n)).map(String::from)
}

#[cfg(unix)]
fn fc_match(pattern: &str) -> Option<String> {
    let out = std::process::Command::new("fc-match").args(["-f", "%{family[0]}", pattern]).output().ok()?;
    let s = String::from_utf8(out.stdout).ok()?.trim().to_owned();
    (!s.is_empty()).then_some(s)
}
