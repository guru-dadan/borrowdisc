//! Gives the Windows program its icon and product name.

fn main() {
    println!("cargo:rerun-if-changed=../../assets/icon.ico");
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let mut resource = winresource::WindowsResource::new();
    resource.set_icon("../../assets/icon.ico");
    resource.set("ProductName", "BorrowDisc");
    resource.set("FileDescription", "BorrowDisc");
    resource
        .compile()
        .expect("cannot add the Windows resources");
}
