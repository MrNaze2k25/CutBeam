//! Icon and version shown by Windows for `cutbeam.exe`.

fn main() {
    println!("cargo:rerun-if-changed=../../assets/cutbeam.ico");
    #[cfg(windows)]
    {
        let mut resource = winresource::WindowsResource::new();
        resource
            .set_icon("../../assets/cutbeam.ico")
            .set("ProductName", "CutBeam")
            .set("FileDescription", "CutBeam")
            .set("LegalCopyright", "MIT OR Apache-2.0");
        if let Err(problem) = resource.compile() {
            // The program works without its icon.
            println!("cargo:warning=no icon in the program: {problem}");
        }
    }
}
