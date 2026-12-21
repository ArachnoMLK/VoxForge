//! Embeds the app icon and version into the program; the updater checks that version.
fn main() {
    println!("cargo::rerun-if-changed=assets/VoxForge.ico");
    winresource::WindowsResource::new()
        .set_icon("assets/VoxForge.ico")
        .set("ProductName", "VoxForge")
        .set("FileDescription", "VoxForge")
        .set("OriginalFilename", "VoxForge.exe")
        .compile()
        .expect("embedding the icon needs windres or rc.exe");
}
