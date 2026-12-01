use ort::init_from;

/// Reuse sherpa's ONNX Runtime and pass an absolute path (see system/sherpa.rs for why);
/// ort PANICS if the library cannot be loaded so existence is verified first, and a panic here
/// would kill the inline-check watcher thread; test executables live in target\debug\deps\ which
/// is one level below the library directory, which is why the exe's parent directory is also probed.
///
/// Note that ort's environment is a process-wide OnceLock, so calling this from several modules
/// is harmless — only the first call actually initialises it.
pub fn ensure_runtime() -> Option<()> {
    let exe_dir = crate::system::paths::bundled_dir();
    let lib = runtime_in(&[Some(exe_dir.as_path()), exe_dir.parent()].into_iter().flatten().collect::<Vec<_>>())?;
    let _ = init_from(lib.display().to_string()).commit();
    Some(())
}

/// The first `<dir>/sherpa/<ONNX Runtime library>` that exists. The name is
/// per system (onnxruntime.dll, libonnxruntime.dylib, libonnxruntime.so):
/// looking only for the .dll meant the voice detector, GECToR and CoEdIT
/// never loaded on Mac and Linux.
fn runtime_in(dirs: &[&std::path::Path]) -> Option<std::path::PathBuf> {
    let name = libloading::library_filename("onnxruntime");
    dirs.iter().map(|d| d.join("sherpa").join(&name)).find(|p| p.exists())
}

#[cfg(test)]
mod tests {
    use super::runtime_in;

    #[test]
    fn finds_this_systems_runtime_file_in_either_folder() {
        let root = std::env::temp_dir().join(format!("sv-onnx-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (exe_dir, parent) = (root.join("deps"), root.clone());
        std::fs::create_dir_all(parent.join("sherpa")).unwrap();
        std::fs::create_dir_all(&exe_dir).unwrap();
        assert_eq!(runtime_in(&[&exe_dir, &parent]), None, "nothing there yet");

        // Only the OTHER systems' names: still not found.
        for other in ["onnxruntime.dll", "libonnxruntime.dylib", "libonnxruntime.so"] {
            if std::ffi::OsStr::new(other) != libloading::library_filename("onnxruntime") {
                std::fs::write(parent.join("sherpa").join(other), b"").unwrap();
            }
        }
        assert_eq!(runtime_in(&[&exe_dir, &parent]), None, "another system's file is not ours");

        let ours = parent.join("sherpa").join(libloading::library_filename("onnxruntime"));
        std::fs::write(&ours, b"").unwrap();
        let found = runtime_in(&[&exe_dir, &parent]);
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(found, Some(ours));
    }
}
