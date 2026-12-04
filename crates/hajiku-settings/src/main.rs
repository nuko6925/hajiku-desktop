//! Hajiku の設定: ユーザ辞書・学習・入力の動作・外付け入力 (Windows)。
//!
//! 辞書と学習は IME と同じ SQLite (`%APPDATA%\Hajiku` / `~/.local/share/hajiku`) を直接編集する。
//! IME は毎回 DB を引くので、変更は次の変換から効く。
//! 入力の動作は Windows は settings.json、Linux は fcitx5 の設定ファイル (hajiku::settings)
#![cfg_attr(windows, windows_subsystem = "windows")]

use eframe::egui::{self, Align, Color32, Layout, RichText};
use hajiku::learn::{LearnEntry, LearningStore};
use hajiku::settings::Settings;
use hajiku::userdict::{self, UserDict, UserWord};

#[derive(Clone, Copy, PartialEq)]
enum Tab {
    Dict,
    Learn,
    Input,
    #[cfg(windows)]
    External,
}

struct App {
    tab: Tab,
    dict: UserDict,
    learn: LearningStore,
    settings: Settings,
    /// 画面の下に出す結果 (エラーは赤)
    status: Option<(String, bool)>,

    // ユーザ辞書
    words: Vec<UserWord>,
    word_query: String,
    new_reading: String,
    new_surface: String,
    /// 編集中の語 (id, よみ, 単語)
    editing: Option<(i64, String, String)>,

    // 学習
    learned: Vec<LearnEntry>,
    learn_query: String,
    learn_counts: (i64, i64),
    confirm_clear: bool,

    // 外付け入力
    #[cfg(windows)]
    apps: Vec<String>,
    #[cfg(windows)]
    new_app: String,
}

impl App {
    fn new() -> App {
        let dir = hajiku::paths::user_dir();
        let _ = std::fs::create_dir_all(&dir);
        let mut app = App {
            tab: start_tab(),
            dict: UserDict::open(&dir),
            learn: LearningStore::open(&dir),
            settings: Settings::load(),
            status: None,
            words: Vec::new(),
            word_query: String::new(),
            new_reading: String::new(),
            new_surface: String::new(),
            editing: None,
            learned: Vec::new(),
            learn_query: String::new(),
            learn_counts: (0, 0),
            confirm_clear: false,
            #[cfg(windows)]
            apps: hajiku::settings::read_external_apps(),
            #[cfg(windows)]
            new_app: String::new(),
        };
        app.reload_words();
        app.reload_learned();
        app
    }

    fn ok(&mut self, msg: impl Into<String>) {
        self.status = Some((msg.into(), false));
    }

    fn err(&mut self, msg: impl Into<String>) {
        self.status = Some((msg.into(), true));
    }

    fn reload_words(&mut self) {
        self.words = self.dict.all();
    }

    fn reload_learned(&mut self) {
        self.learned = self.learn.entries(self.learn_query.trim(), 1000);
        self.learn_counts = self.learn.counts();
    }

    fn save_settings(&mut self) {
        match self.settings.save() {
            Ok(()) => {
                reload_ime();
                self.ok("保存しました (次に入力欄を選んだ時から効きます)");
            }
            Err(e) => self.err(format!("設定を保存できません: {e}")),
        }
    }

    // ---- ユーザ辞書 ----

    fn dict_tab(&mut self, ui: &mut egui::Ui) {
        ui.label("変換の候補に出したい語を、よみ (ひらがな) と一緒に登録します。");
        ui.add_space(6.0);
        // 追加
        let mut add = false;
        ui.horizontal(|ui| {
            ui.label("よみ");
            let r = ui.add(egui::TextEdit::singleline(&mut self.new_reading).hint_text("はじく").desired_width(150.0));
            ui.label("単語");
            let s = ui.add(egui::TextEdit::singleline(&mut self.new_surface).hint_text("Hajiku").desired_width(180.0));
            let enter = (r.lost_focus() || s.lost_focus()) && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if ui.button("追加").clicked() || enter {
                add = true;
            }
        });
        if add {
            let (r, s) = (self.new_reading.trim().to_owned(), self.new_surface.trim().to_owned());
            if r.is_empty() || s.is_empty() {
                self.err("よみと単語を入れてください");
            } else if !userdict::is_valid_reading(&r) {
                self.err("よみはひらがな (と英数字・- _ ') で入れてください");
            } else if self.dict.add(&r, &s) {
                self.ok(format!("「{s}」({}) を登録しました", userdict::normalize(&r)));
                self.new_reading.clear();
                self.new_surface.clear();
                self.reload_words();
            } else {
                self.err("同じよみと単語がもう登録されています");
            }
        }
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut self.word_query).hint_text("よみか単語で絞り込む").desired_width(220.0));
            ui.label(format!("{} 語", self.words.len()));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.button("書き出し…").clicked() {
                    self.export_words();
                }
                if ui.button("読み込み…").on_hover_text("Google 日本語入力・Mozc・Microsoft IME・ATOK のテキスト、Mac / iPhone のテキスト置換 (.plist)").clicked() {
                    self.import_words();
                }
            });
        });
        ui.separator();

        let q = self.word_query.trim().to_owned();
        let qn = userdict::normalize(&q);
        let shown: Vec<UserWord> = self
            .words
            .iter()
            .filter(|w| q.is_empty() || w.reading.contains(&qn) || w.surface.contains(&q))
            .cloned()
            .collect();
        if shown.is_empty() {
            ui.add_space(20.0);
            ui.vertical_centered(|ui| ui.weak(if self.words.is_empty() { "まだ登録した語はありません" } else { "見つかりません" }));
            return;
        }
        let mut delete = None;
        let mut save_edit = None;
        let row_h = ui.spacing().interact_size.y + 4.0;
        egui::ScrollArea::vertical().auto_shrink([false, false]).show_rows(ui, row_h, shown.len(), |ui, range| {
            egui::Grid::new("words").num_columns(3).striped(true).min_col_width(60.0).show(ui, |ui| {
                for w in &shown[range] {
                    match &mut self.editing {
                        Some((id, r, s)) if *id == w.id => {
                            ui.add(egui::TextEdit::singleline(r).desired_width(150.0));
                            ui.add(egui::TextEdit::singleline(s).desired_width(200.0));
                            ui.horizontal(|ui| {
                                if ui.button("保存").clicked() {
                                    save_edit = Some((*id, r.clone(), s.clone()));
                                }
                                if ui.button("やめる").clicked() {
                                    save_edit = Some((0, String::new(), String::new()));
                                }
                            });
                        }
                        _ => {
                            ui.label(&w.reading);
                            ui.label(RichText::new(&w.surface).strong());
                            ui.horizontal(|ui| {
                                if ui.small_button("編集").clicked() {
                                    self.editing = Some((w.id, w.reading.clone(), w.surface.clone()));
                                }
                                if ui.small_button("削除").clicked() {
                                    delete = Some(w.clone());
                                }
                            });
                        }
                    }
                    ui.end_row();
                }
            });
        });
        if let Some(w) = delete {
            self.dict.delete(w.id);
            self.ok(format!("「{}」を削除しました", w.surface));
            self.reload_words();
        }
        match save_edit {
            Some((0, ..)) => self.editing = None,
            Some((id, r, s)) => {
                if s.trim().is_empty() || !userdict::is_valid_reading(&r) {
                    self.err("よみはひらがな、単語は空にできません");
                } else if self.dict.update(id, &r, &s) {
                    self.ok("変更しました");
                    self.editing = None;
                    self.reload_words();
                } else {
                    self.err("変更できません (同じよみと単語がもうあります)");
                }
            }
            None => {}
        }
    }

    fn import_words(&mut self) {
        let Some(path) = rfd::FileDialog::new()
            .set_title("ユーザ辞書の読み込み")
            .add_filter("辞書のテキスト / テキスト置換", &["txt", "tsv", "csv", "plist"])
            .add_filter("すべてのファイル", &["*"])
            .pick_file()
        else {
            return;
        };
        match std::fs::read(&path) {
            Ok(b) => {
                let words = userdict::parse_file(&b);
                if words.is_empty() {
                    self.err("読み込める語がありませんでした");
                    return;
                }
                let r = self.dict.add_all(&words);
                self.ok(format!("{} 語を追加しました (もうあった {} 語・読めなかった {} 語は飛ばしました)", r.added, r.duplicate, r.invalid));
                self.reload_words();
            }
            Err(e) => self.err(format!("読めません: {e}")),
        }
    }

    fn export_words(&mut self) {
        let Some(path) = rfd::FileDialog::new()
            .set_title("ユーザ辞書の書き出し")
            .set_file_name("hajiku-userdict.txt")
            .add_filter("テキスト (Google 日本語入力・Mozc と同じ形式)", &["txt"])
            .save_file()
        else {
            return;
        };
        let words = self.dict.all();
        match std::fs::write(&path, userdict::write_file(&words)) {
            Ok(()) => self.ok(format!("{} 語を書き出しました: {}", words.len(), path.display())),
            Err(e) => self.err(format!("書き出せません: {e}")),
        }
    }

    // ---- 学習 ----

    fn learn_tab(&mut self, ui: &mut egui::Ui) {
        if ui
            .checkbox(&mut self.settings.learn, "確定した語を覚えて、次から先に出す")
            .on_hover_text("パスワード欄では、この設定にかかわらず覚えません")
            .changed()
        {
            self.save_settings();
        }
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            if ui.add(egui::TextEdit::singleline(&mut self.learn_query).hint_text("よみか単語で絞り込む").desired_width(220.0)).changed() {
                self.reload_learned();
            }
            ui.label(format!("{} 語 (次の語のつながり {} 件)", self.learn_counts.0, self.learn_counts.1));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.button("すべて消去…").clicked() {
                    self.confirm_clear = true;
                }
                if ui.button("最新にする").clicked() {
                    self.reload_learned();
                }
            });
        });
        ui.separator();
        if self.learned.is_empty() {
            ui.add_space(20.0);
            ui.vertical_centered(|ui| ui.weak(if self.learn_counts.0 == 0 { "まだ覚えた語はありません" } else { "見つかりません" }));
        } else {
            let now = now_ms();
            let mut forget = None;
            let row_h = ui.spacing().interact_size.y + 4.0;
            let items = self.learned.clone();
            egui::ScrollArea::vertical().auto_shrink([false, false]).show_rows(ui, row_h, items.len(), |ui, range| {
                egui::Grid::new("learned").num_columns(5).striped(true).min_col_width(50.0).show(ui, |ui| {
                    for e in &items[range] {
                        ui.label(&e.reading);
                        ui.label(RichText::new(&e.surface).strong());
                        ui.weak(format!("{} 回", e.count));
                        ui.weak(ago(now, e.last));
                        if ui.small_button("忘れる").clicked() {
                            forget = Some(e.clone());
                        }
                        ui.end_row();
                    }
                });
            });
            if let Some(e) = forget {
                self.learn.forget(&e.reading, &e.surface);
                self.ok(format!("「{}」({}) を忘れました", e.surface, e.reading));
                self.reload_learned();
            }
        }
        if self.confirm_clear {
            let mut close = false;
            egui::Modal::new(egui::Id::unique("confirm_clear")).show(ui.ctx(), |ui| {
                ui.set_width(320.0);
                ui.heading("学習をすべて消去しますか？");
                ui.add_space(4.0);
                ui.label("覚えた変換と次の語のつながりが消えます。ユーザ辞書は消えません。元に戻せません。");
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.button(RichText::new("消去する").color(Color32::from_rgb(0xD0, 0x30, 0x30))).clicked() {
                        self.learn.clear();
                        self.ok("学習をすべて消去しました");
                        self.reload_learned();
                        close = true;
                    }
                    if ui.button("やめる").clicked() {
                        close = true;
                    }
                });
            });
            if close {
                self.confirm_clear = false;
            }
        }
    }

    // ---- 入力の動作 ----

    fn input_tab(&mut self, ui: &mut egui::Ui) {
        let s = &mut self.settings;
        let mut changed = false;
        ui.heading("入力モード");
        changed |= ui
            .checkbox(&mut s.start_direct, "最初は直接入力 (半角英数) にする")
            .on_hover_text("オフ: 入力欄を選んだ時から日本語入力。半角/全角・変換・ひらがなキーで切り替えられるのは同じです")
            .changed();
        changed |= ui.checkbox(&mut s.fullwidth_space, "日本語入力中の空白を全角にする").changed();
        ui.add_space(10.0);
        ui.heading("候補");
        changed |= ui
            .checkbox(&mut s.predict_next, "確定のあとに次の語の候補を候補ウィンドウにも出す")
            .on_hover_text("オンスクリーンキーボードの候補バーには常に出ます。候補はクリックで入力でき、キー操作は横取りしません")
            .changed();
        changed |= ui.checkbox(&mut s.candidates_only_on_osk, "オンスクリーンキーボードを出している間は、候補をキーボードにだけ出す").changed();
        #[cfg(unix)]
        {
            changed |= ui.checkbox(&mut s.vertical_candidates, "候補を縦に並べる").changed();
        }
        ui.add_space(10.0);
        ui.heading("学習");
        changed |= ui.checkbox(&mut s.learn, "確定した語を覚えて、次から先に出す").changed();
        if changed {
            self.save_settings();
        }
        ui.add_space(16.0);
        ui.weak(format!("設定ファイル: {}", Settings::path().display()));
        #[cfg(unix)]
        ui.weak("fcitx5 の設定画面の「Hajiku」と同じ設定です。");
    }

    // ---- 外付け入力 (Windows) ----

    #[cfg(windows)]
    fn external_tab(&mut self, ui: &mut egui::Ui) {
        ui.label("IME の DLL を読み込めないアプリ (Easy Anti-Cheat で守られたゲームなど) 用です。");
        ui.label("一覧のアプリが前面にある間は、常駐している Hajiku キーボードがキーを受け取って変換し、確定した文字を送ります。");
        ui.add_space(6.0);
        let mut changed = false;
        let mut add = false;
        ui.horizontal(|ui| {
            let r = ui.add(egui::TextEdit::singleline(&mut self.new_app).hint_text("VRChat.exe / 窓のタイトル").desired_width(260.0));
            if ui.button("追加").clicked() || (r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))) {
                add = true;
            }
        });
        if add {
            let a = self.new_app.trim().to_owned();
            if a.is_empty() {
                self.err("exe の名前か窓のタイトルを入れてください");
            } else if self.apps.iter().any(|x| x.eq_ignore_ascii_case(&a)) {
                self.err("もう一覧にあります");
            } else {
                self.apps.push(a);
                self.new_app.clear();
                changed = true;
            }
        }
        ui.separator();
        let mut remove = None;
        egui::Grid::new("apps").num_columns(2).striped(true).min_col_width(200.0).show(ui, |ui| {
            for (i, a) in self.apps.iter().enumerate() {
                ui.label(RichText::new(a).monospace());
                if ui.small_button("削除").clicked() {
                    remove = Some(i);
                }
                ui.end_row();
            }
        });
        if self.apps.is_empty() {
            ui.weak("一覧は空です (外付け入力は使いません)");
        }
        if let Some(i) = remove {
            self.apps.remove(i);
            changed = true;
        }
        if changed {
            match hajiku::settings::write_external_apps(&self.apps) {
                Ok(()) => self.ok("保存しました (次にアプリが前面になった時から効きます)"),
                Err(e) => self.err(format!("保存できません: {e}")),
            }
        }
        ui.add_space(12.0);
        ui.weak("exe の名前はタスクマネージャーの「詳細」で分かります。名前が取れないアプリ (EAC で守られたものなど) は、窓のタイトルで見分けます。");
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        egui::Panel::top("tabs").show(ui, |ui| {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                let before = self.tab;
                ui.selectable_value(&mut self.tab, Tab::Dict, "ユーザ辞書");
                ui.selectable_value(&mut self.tab, Tab::Learn, "学習");
                ui.selectable_value(&mut self.tab, Tab::Input, "入力の動作");
                #[cfg(windows)]
                ui.selectable_value(&mut self.tab, Tab::External, "外付け入力");
                if self.tab != before {
                    self.status = None;
                    self.editing = None;
                    // ほかで変わっているかもしれない (IME が覚えた語など)
                    match self.tab {
                        Tab::Dict => self.reload_words(),
                        Tab::Learn => self.reload_learned(),
                        Tab::Input => self.settings = Settings::load(),
                        #[cfg(windows)]
                        Tab::External => self.apps = hajiku::settings::read_external_apps(),
                    }
                }
            });
            ui.add_space(2.0);
        });
        egui::Panel::bottom("status").show(ui, |ui| {
            ui.add_space(2.0);
            match &self.status {
                Some((m, true)) => ui.colored_label(Color32::from_rgb(0xD0, 0x30, 0x30), m),
                Some((m, false)) => ui.label(m),
                None => ui.weak(format!("Hajiku {}", env!("CARGO_PKG_VERSION"))),
            };
            ui.add_space(2.0);
        });
        egui::CentralPanel::default().show(ui, |ui| match self.tab {
            Tab::Dict => self.dict_tab(ui),
            Tab::Learn => self.learn_tab(ui),
            Tab::Input => self.input_tab(ui),
            #[cfg(windows)]
            Tab::External => self.external_tab(ui),
        });
    }
}

/// `--tab learn` などで最初に開く画面 (トレイのメニューから)
fn start_tab() -> Tab {
    let mut it = std::env::args().skip_while(|a| a != "--tab").skip(1);
    match it.next().as_deref() {
        Some("learn") => Tab::Learn,
        Some("input") => Tab::Input,
        #[cfg(windows)]
        Some("external") => Tab::External,
        _ => Tab::Dict,
    }
}

fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

/// 「3 日前」など
fn ago(now: i64, t: i64) -> String {
    let s = (now - t).max(0) / 1000;
    match s {
        0..60 => "今".into(),
        60..3600 => format!("{} 分前", s / 60),
        3600..86400 => format!("{} 時間前", s / 3600),
        86400..2_592_000 => format!("{} 日前", s / 86400),
        2_592_000..31_536_000 => format!("{} か月前", s / 2_592_000),
        _ => format!("{} 年前", s / 31_536_000),
    }
}

/// 設定を変えたことを IME に知らせる (Linux: fcitx5 に読み直させる。Windows は IME がファイルの更新を見る)
fn reload_ime() {
    #[cfg(unix)]
    {
        let _ = std::process::Command::new("fcitx5-remote")
            .arg("-r")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
    }
}

/// 日本語のフォント (ファイル, ttc の何番目)
fn ja_font() -> Option<(Vec<u8>, u32)> {
    #[cfg(windows)]
    {
        let fonts = std::path::PathBuf::from(std::env::var_os("WINDIR").unwrap_or_else(|| "C:\\Windows".into())).join("Fonts");
        // Yu Gothic UI は YuGothM.ttc の 1 番目 (0: Yu Gothic Medium)
        for (f, i) in [("YuGothM.ttc", 1), ("YuGothR.ttc", 1), ("meiryo.ttc", 2), ("msgothic.ttc", 1)] {
            if let Ok(b) = std::fs::read(fonts.join(f)) {
                return Some((b, i));
            }
        }
        None
    }
    #[cfg(unix)]
    {
        let out = std::process::Command::new("fc-match").args(["-f", "%{file}\n%{index}", "sans-serif:lang=ja"]).output().ok()?;
        let s = String::from_utf8_lossy(&out.stdout).into_owned();
        let mut it = s.lines();
        let file = it.next()?;
        let index = it.next().and_then(|i| i.trim().parse().ok()).unwrap_or(0);
        Some((std::fs::read(file).ok()?, index))
    }
}

fn setup_fonts(ctx: &egui::Context) {
    let Some((data, index)) = ja_font() else { return };
    let mut fd = egui::FontData::from_owned(data);
    fd.index = index;
    let mut defs = egui::FontDefinitions::default();
    defs.font_data.insert("ja".into(), std::sync::Arc::new(fd));
    // 英数字は既定のまま、無い字 (かな・漢字) を日本語のフォントで
    for fam in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
        defs.families.entry(fam).or_default().push("ja".into());
    }
    ctx.set_fonts(defs);
}

fn main() -> eframe::Result {
    let opts = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Hajiku の設定")
            .with_app_id("hajiku-settings")
            .with_inner_size([680.0, 520.0])
            .with_min_inner_size([480.0, 360.0])
            .with_icon(egui::IconData { rgba: include_bytes!("../../../data/icon/hajiku-128.rgba").to_vec(), width: 128, height: 128 }),
        ..Default::default()
    };
    eframe::run_native(
        "hajiku-settings",
        opts,
        Box::new(|cc| {
            setup_fonts(&cc.egui_ctx);
            Ok(Box::new(App::new()))
        }),
    )
}
