fn main() {
    let folder = std::env::var("CARGO_MANIFEST_DIR").unwrap();
    for (program, script) in [
        ("bios", "bios.ld"),
        ("kerneltest", "test.ld"),
        ("cardtest", "test.ld"),
        ("exectest", "test.ld"),
        ("iotest", "test.ld"),
        ("systest", "test.ld"),
        ("child", "child.ld"),
    ] {
        println!("cargo:rustc-link-arg-bin={program}=-T{folder}/{script}");
        println!("cargo:rustc-link-arg-bin={program}=--oformat=binary");
        println!("cargo:rerun-if-changed={script}");
    }
}
