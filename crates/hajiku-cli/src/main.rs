//! 動作確認用。
//!
//!   hajiku-cli convert きょうはいいてんき     … かなの読みを変換して候補を出す
//!   hajiku-cli romaji kyouhaiitenki           … ローマ字を打って変換・確定 (スペース→Enter)
//!   hajiku-cli repl                           … 1 行ずつローマ字を打つ。:space :enter :bs :esc :f7 :sel N などのコマンド
//!
//! 辞書は $HAJIKU_DICT_DIR (無ければ既定の場所)。学習は一時ディレクトリに保存 (--learn で既定の場所)

use hajiku::{open_engine, paths, KeyInput, Session, SpecialKey};
use std::io::BufRead;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let learn = args.iter().any(|a| a == "--learn");
    let args: Vec<&str> = args
        .iter()
        .filter(|a| *a != "--learn")
        .map(|s| s.as_str())
        .collect();
    let user = if learn {
        paths::user_dir()
    } else {
        std::env::temp_dir().join("hajiku-cli")
    };
    let (engine, err) = open_engine(paths::dict_dir(), user);
    if let Some(e) = err {
        eprintln!("辞書を開けません: {e}");
    }
    match args.as_slice() {
        ["convert", r, ..] => {
            let t = std::time::Instant::now();
            let c = engine.lock().unwrap().candidates(r, None);
            let el = t.elapsed();
            for (i, c) in c.iter().take(30).enumerate() {
                println!(
                    "{:2} {} (len {}{})",
                    i + 1,
                    c.text,
                    c.reading_len,
                    if c.learnable { "" } else { ", 学習しない" }
                );
            }
            eprintln!("{} 件 {:?}", c.len(), el);
        }
        ["romaji", r, ..] => {
            let mut s = Session::new(engine);
            for c in r.chars() {
                s.process_key(KeyInput::Char(c), 0);
            }
            println!("未確定: {}", s.preedit().0);
            s.process_key(KeyInput::Special(SpecialKey::Space), 0);
            println!("変換: {}", s.preedit().0);
            s.process_key(KeyInput::Special(SpecialKey::Enter), 0);
            println!("確定: {}  残り: {}", s.take_commit(), s.preedit().0);
            show(&s);
        }
        ["repl"] => repl(Session::new(engine)),
        ["osk-client"] => osk_client(Session::new(engine)),
        _ => eprintln!("usage: hajiku-cli (convert <よみ> | romaji <ローマ字> | repl | osk-client) [--learn]"),
    }
}

fn show(s: &Session) {
    let (p, cur, hl) = s.preedit();
    if !p.is_empty() {
        println!("[{p}] cursor={cur} hl={hl:?}");
    }
    let c = s.candidates();
    if !c.is_empty() {
        let line: Vec<String> = c
            .iter()
            .take(12)
            .enumerate()
            .map(|(i, c)| {
                if Some(i) == s.selected() {
                    format!("*{}", c.text)
                } else {
                    c.text.clone()
                }
            })
            .collect();
        println!(
            "{}{}",
            if s.is_predicting() {
                "予測: "
            } else {
                "候補: "
            },
            line.join(" | ")
        );
    }
}

fn repl(mut s: Session) {
    let stdin = std::io::stdin();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        for tok in line.split_whitespace() {
            let k = |k| KeyInput::Special(k);
            match tok {
                ":space" => drop(s.process_key(k(SpecialKey::Space), 0)),
                ":enter" => drop(s.process_key(k(SpecialKey::Enter), 0)),
                ":bs" => drop(s.process_key(k(SpecialKey::Backspace), 0)),
                ":esc" => drop(s.process_key(k(SpecialKey::Escape), 0)),
                ":left" => drop(s.process_key(k(SpecialKey::Left), 0)),
                ":right" => drop(s.process_key(k(SpecialKey::Right), 0)),
                ":f6" => drop(s.process_key(k(SpecialKey::F6), 0)),
                ":f7" => drop(s.process_key(k(SpecialKey::F7), 0)),
                ":f8" => drop(s.process_key(k(SpecialKey::F8), 0)),
                ":f9" => drop(s.process_key(k(SpecialKey::F9), 0)),
                ":f10" => drop(s.process_key(k(SpecialKey::F10), 0)),
                t if t.starts_with(":sel") => {
                    if let Ok(n) = t[4..].parse::<usize>() {
                        s.select_candidate(n.saturating_sub(1));
                    }
                }
                t if t.starts_with(":tap") => {
                    if let Ok(n) = t[4..].parse::<usize>() {
                        s.osk_tap(n);
                    }
                }
                t => {
                    for c in t.chars() {
                        s.process_key(KeyInput::Char(c), 0);
                    }
                }
            }
        }
        let c = s.take_commit();
        if !c.is_empty() {
            println!("確定: {c}");
        }
        show(&s);
    }
}

/// オンスクリーンキーボードの確認用: IME のふりをして OSK につなぎ、確定した文字列を出す
fn osk_client(mut s: Session) {
    use hajiku::osk_ipc::{apply, OskLink, OskSnapshot};
    let mut link = OskLink::new();
    loop {
        if !link.connect() {
            std::thread::sleep(std::time::Duration::from_millis(200));
            continue;
        }
        match link.receive() {
            None => continue,
            Some(msgs) => {
                for m in &msgs {
                    if *m == hajiku::osk_ipc::ToIme::Hello {
                        link.forget_last();
                    }
                    apply(&mut s, m);
                }
                let c = s.take_commit();
                if !c.is_empty() {
                    println!("確定: {c}");
                }
                for k in s.take_forward() {
                    println!("キー: {k:?}");
                }
                if !msgs.is_empty() {
                    eprintln!("未確定: [{}] 候補 {} 件", s.preedit().0, s.candidates().len());
                }
                link.publish(&OskSnapshot::of(&s, true));
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}
