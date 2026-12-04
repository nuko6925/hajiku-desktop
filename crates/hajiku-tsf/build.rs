//! Windows: DLL にアイコン (data/icon/hajiku.ico) を入れる。IME の一覧 (RegisterProfile の 0 番目のアイコン) に出る。
//! MSVC のツール (rc.exe) を使うので、MSVC でビルドする時だけ (Linux からの確認用のクロスビルドでは入れない)
fn main() {
    println!("cargo:rerun-if-changed=../../data/icon/hajiku.ico");
    let windows = std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows");
    let msvc = std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc");
    if windows && msvc {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("../../data/icon/hajiku.ico");
        if let Err(e) = res.compile() {
            // アイコンが無くても動くので、ビルドは止めない
            println!("cargo:warning=アイコンを入れられません: {e}");
        }
    }
}
