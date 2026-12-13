#[path = "src/icon.rs"]
mod icon;

fn main() {
    slint_build::compile("ui/app.slint").unwrap();

    #[cfg(windows)]
    {
        // 应用图标：程序化生成，exe 资源与运行时托盘/窗口图标共用同一份
        let out_dir = std::env::var("OUT_DIR").expect("OUT_DIR 未设置");
        let ico = std::path::Path::new(&out_dir).join("basalt.ico");
        std::fs::write(&ico, icon::build_ico()).expect("写图标失败");
        let mut res = winres::WindowsResource::new();
        res.set_icon(ico.to_str().unwrap());
        res.compile().expect("winres 资源编译失败");
    }
}