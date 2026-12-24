fn main() {
    #[cfg(windows)]
    {
        println!("cargo:rerun-if-changed=assets/icon.ico");
        let mut res = winres::WindowsResource::new();
        res.set_icon("assets/icon.ico");
        res.set("ProductName", "RazerControl");
        res.set("FileDescription", "RazerControl");
        res.compile().expect("Failed to compile Windows icon resource");
    }
}
