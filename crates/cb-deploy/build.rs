//! Embeds the files to install, the icon and the Windows manifest.

use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-env-changed=CUTBEAM_PAYLOAD");
    println!("cargo:rerun-if-changed=../../assets/cutbeam.ico");
    let out = PathBuf::from(std::env::var_os("OUT_DIR").unwrap_or_default()).join("payload.zip");
    // The `package` tool sets this. Other builds make an empty installer.
    let payload = match std::env::var_os("CUTBEAM_PAYLOAD") {
        Some(path) => {
            println!("cargo:rerun-if-changed={}", PathBuf::from(&path).display());
            std::fs::read(&path)
        }
        None => Ok(Vec::new()),
    };
    if let Err(problem) = payload.and_then(|data| std::fs::write(&out, data)) {
        println!("cargo:error=cannot embed the files to install: {problem}");
    }
    #[cfg(windows)]
    {
        let mut resource = winresource::WindowsResource::new();
        resource
            .set_icon("../../assets/cutbeam.ico")
            .set("ProductName", "CutBeam")
            .set("FileDescription", "CutBeam setup")
            .set("LegalCopyright", "MIT OR Apache-2.0")
            .set_manifest(MANIFEST);
        if let Err(problem) = resource.compile() {
            println!("cargo:error=cannot embed the manifest: {problem}");
        }
    }
}

/// `asInvoker`: everything goes in the user's own folders, so no administrator
/// rights are needed.
#[cfg(windows)]
const MANIFEST: &str = r#"
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <trustInfo xmlns="urn:schemas-microsoft-com:asm.v3">
    <security>
      <requestedPrivileges>
        <requestedExecutionLevel level="asInvoker" uiAccess="false"/>
      </requestedPrivileges>
    </security>
  </trustInfo>
  <compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1">
    <application>
      <supportedOS Id="{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}"/>
    </application>
  </compatibility>
</assembly>
"#;
