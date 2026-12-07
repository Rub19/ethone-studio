fn main() {
    // CLIP_NO_RC : vérification croisée depuis Linux, sans rc.exe.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") && std::env::var_os("CLIP_NO_RC").is_none() {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("../../crates/studio-ui/assets/icons/clip.ico");
        res.compile().expect("icône Windows");
    }
    // Hash of the FFmpeg build published next to the release (set by the release workflow).
    println!("cargo:rerun-if-env-changed=CLIP_FFMPEG_SHA256");
    println!("cargo:rerun-if-env-changed=CLIP_FFMPEG_SIZE");
    println!("cargo:rerun-if-env-changed=CLIP_NO_RC");
}
