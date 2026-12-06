// Standalone process fixture compiled by the Windows playback tests.
use std::{env, fs, path::Path, thread, time::Duration};
fn main() {
    let args: Vec<_> = env::args().collect();
    match args.get(1).map(String::as_str) {
        Some("-version") => println!("ffmpeg version test-build"),
        Some("-encoders") => println!(" V..... libx264\n A..... aac \n S..... webvtt "),
        Some("-decoders" | "-filters") => (),
        Some("-muxers") => println!(" E hls"),
        Some("-h") => println!("hls muxer supports fmp4"),
        _ if args[0].contains("failing-ffmpeg") => std::process::exit(1),
        _ if args[0].contains("running-ffmpeg") => {
            let variant = Path::new(args.last().unwrap());
            let work = variant.parent().unwrap();
            fs::create_dir_all(work).unwrap();
            fs::write(work.join("init.mp4"), b"init").unwrap();
            fs::write(work.join("segment_00000.m4s"), b"segment").unwrap();
            fs::write(variant, "#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-TARGETDURATION:1\n#EXT-X-MAP:URI=\"init.mp4\"\n#EXTINF:1.0,\nsegment_00000.m4s\n").unwrap();
            thread::sleep(Duration::from_secs(5));
        }
        _ => (),
    }
}
