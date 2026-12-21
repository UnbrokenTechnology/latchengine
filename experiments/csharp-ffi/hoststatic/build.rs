//! Links the Native AOT static library of `logic` and the .NET runtime archives (macOS arm64).
//! NATIVEAOT_DIR: `.../microsoft.netcore.app.runtime.nativeaot.osx-arm64/<version>/runtimes/osx-arm64/native`
//! in the NuGet package cache. LOGIC_STATIC_DIR: the folder holding `gamelogic.a`
//! (`dotnet publish logic -r osx-arm64 -p:NativeLib=Static -o <dir>`).
fn main() {
    println!("cargo:rerun-if-env-changed=NATIVEAOT_DIR");
    println!("cargo:rerun-if-env-changed=LOGIC_STATIC_DIR");
    let rt = std::env::var("NATIVEAOT_DIR").expect("set NATIVEAOT_DIR (see build.rs)");
    let logic = std::env::var("LOGIC_STATIC_DIR").expect("set LOGIC_STATIC_DIR (see build.rs)");
    println!("cargo:rustc-link-arg={logic}/gamelogic.a");
    println!("cargo:rustc-link-arg={rt}/libbootstrapperdll.o");
    for l in ["libRuntime.WorkstationGC.a","libeventpipe-disabled.a","libstandalonegc-disabled.a","libaotminipal.a","libSystem.Native.a","libstdc++compat.a"] {
        println!("cargo:rustc-link-arg={rt}/{l}");
    }
    for f in ["Foundation","CoreFoundation","Security","GSS"] { println!("cargo:rustc-link-arg=-Wl,-framework,{f}"); }
    println!("cargo:rustc-link-arg=-lc++");
    println!("cargo:rustc-link-arg=-lz");
    println!("cargo:rustc-link-arg=-licucore");
}
