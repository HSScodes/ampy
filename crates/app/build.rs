fn main() {
    #[cfg(windows)]
    {
        let mut res = winres::WindowsResource::new();
        res.set_icon("assets/ampy.ico");
        res.set("ProductName", "Ampy");
        res.set("FileDescription", "Ampy - PC companion and system monitor");
        if let Err(error) = res.compile() {
            // A missing rc.exe should not break the build; the exe just ships
            // without an embedded icon.
            println!("cargo:warning=icon resource not embedded: {error}");
        }
    }
    println!("cargo:rerun-if-changed=assets/ampy.ico");
}
