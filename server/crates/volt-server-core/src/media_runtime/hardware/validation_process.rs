use std::ffi::OsString;
use std::fs;
use std::path::Path;
use std::process::{Child as CommandChild, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Result, bail};
use volt_model::common::time::TimestampMs;

use super::VALIDATION_TIMEOUT;

pub(super) fn smoke_validate_hls(
    ffmpeg_path: &Path,
    validation_root_dir: &Path,
    label: &str,
    video_args: &[&str],
) -> Result<()> {
    let run_root = validation_root_dir.join(format!("{}-{}", label, TimestampMs::now().0));
    fs::create_dir_all(&run_root)?;
    let mut args = vec![
        "-nostdin".to_string(),
        "-hide_banner".to_string(),
        "-loglevel".to_string(),
        "error".to_string(),
        "-y".to_string(),
        "-f".to_string(),
        "lavfi".to_string(),
        "-i".to_string(),
        "testsrc2=size=1280x720:rate=30".to_string(),
        "-f".to_string(),
        "lavfi".to_string(),
        "-i".to_string(),
        "sine=frequency=1000:sample_rate=48000".to_string(),
        "-t".to_string(),
        "2".to_string(),
        "-map".to_string(),
        "0:v:0".to_string(),
        "-map".to_string(),
        "1:a:0".to_string(),
        "-sn".to_string(),
        "-dn".to_string(),
        "-f".to_string(),
        "hls".to_string(),
        "-hls_time".to_string(),
        "1".to_string(),
        "-hls_playlist_type".to_string(),
        "event".to_string(),
        "-hls_flags".to_string(),
        "independent_segments+temp_file".to_string(),
        "-hls_segment_type".to_string(),
        "fmp4".to_string(),
        "-hls_fmp4_init_filename".to_string(),
        "init.mp4".to_string(),
        "-hls_segment_filename".to_string(),
        "segment_%05d.m4s".to_string(),
        "-start_number".to_string(),
        "0".to_string(),
    ];
    args.extend(video_args.iter().map(|value| (*value).to_string()));
    args.extend([
        "-c:a".to_string(),
        "aac".to_string(),
        "-b:a".to_string(),
        "128k".to_string(),
        "-ac".to_string(),
        "2".to_string(),
        "variant.m3u8".to_string(),
    ]);

    let args = args.into_iter().map(OsString::from).collect::<Vec<_>>();
    let result = run_validation_compilation(ffmpeg_path, &args, &run_root);
    let _ = fs::remove_dir_all(&run_root);
    result
}

pub(super) fn run_validation_compilation(
    program: &Path,
    args: &[OsString],
    current_dir: &Path,
) -> Result<()> {
    let mut child = Command::new(program)
        .args(args)
        .current_dir(current_dir)
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()?;
    let started_at = Instant::now();
    loop {
        if let Some(status) = child.try_wait()? {
            if !status.success() {
                let stderr = read_validation_stderr(&mut child)?;
                bail!(
                    "validation ffmpeg exited with status {status}: {}",
                    stderr.trim()
                );
            }
            let manifest = current_dir.join("variant.m3u8");
            let init = current_dir.join("init.mp4");
            let segment = current_dir.join("segment_00000.m4s");
            if manifest.exists() && init.exists() && segment.exists() {
                return Ok(());
            }
            let stderr = read_validation_stderr(&mut child)?;
            bail!(
                "validation ffmpeg did not emit the expected HLS outputs: {}",
                stderr.trim()
            );
        }
        if started_at.elapsed() >= VALIDATION_TIMEOUT {
            let _ = child.kill();
            let _ = child.wait();
            let stderr = read_validation_stderr(&mut child)?;
            bail!("validation ffmpeg timed out: {}", stderr.trim());
        }
        thread::sleep(Duration::from_millis(100));
    }
}

fn read_validation_stderr(child: &mut CommandChild) -> Result<String> {
    let mut stderr = String::new();
    if let Some(mut pipe) = child.stderr.take() {
        use std::io::Read as _;
        pipe.read_to_string(&mut stderr)?;
    }
    Ok(stderr)
}
