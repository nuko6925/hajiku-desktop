//! 候補を出してみる: cargo run --release -p hajiku-core --example cands -- <dict_dir> <よみ>...
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let (mut c, e) = hajiku::converter::Converter::open(std::path::Path::new(&a[1]), &std::env::temp_dir().join("hajiku-cands"));
    if let Some(e) = e {
        eprintln!("{e}");
    }
    for r in &a[2..] {
        let v = c.candidates(r, None);
        println!("{r}: {:?}", v.iter().take(12).map(|x| format!("{}[{}]{}", x.text, x.reading_len, x.reading.as_deref().unwrap_or(""))).collect::<Vec<_>>());
    }
}
