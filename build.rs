//! Embeds the app icon (and version info) into `metis.exe` on Windows.

fn main() {
    println!("cargo:rerun-if-changed=packaging/metis.ico");
    #[cfg(windows)]
    {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("packaging/metis.ico");
        res.set("ProductName", "Metis");
        res.set("FileDescription", "Metis");
        res.compile().expect("embed Windows resources");
    }
}
