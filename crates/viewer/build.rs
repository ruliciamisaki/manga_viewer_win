// MangaViewer.exe にアイコンを入れる。絵の作り方は icon/make.mjs
fn main() {
    println!("cargo:rerun-if-changed=icon/app.ico");
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        // 説明は、タスクバーの右クリックメニューやタスクマネージャーに出る名前になる
        winresource::WindowsResource::new()
            .set_icon("icon/app.ico")
            .set("FileDescription", "漫画翻訳ビューア")
            .set("ProductName", "漫画翻訳ビューア")
            .compile()
            .expect("アイコンを埋め込めません");
    }
}
