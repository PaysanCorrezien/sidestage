fn main() {
    let root = "minhook/src";
    let mut build = cc::Build::new();
    for file in ["buffer.c", "hook.c", "trampoline.c", "hde/hde64.c"] {
        build.file(format!("{root}/{file}"));
    }
    build.warnings(false).compile("minhook");
    println!("cargo:rerun-if-changed={root}");
}
