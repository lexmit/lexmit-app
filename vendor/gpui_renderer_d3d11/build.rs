// Lexmit app patch: shaders compile at run time (see shader_resources in
// directx_renderer.rs), so the build needs no fxc.exe and can run on any host.
fn main() {
    println!("cargo:rerun-if-changed=build.rs");
}
