fn main() {
    let args: Vec<String> = std::env::args().collect();
    let (mix, _) = gleam_lib::sing::decode_stereo(&args[1]).unwrap();
    let t = std::time::Instant::now();
    let mut s = gleam_lib::sing::Separator::load().unwrap();
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let v = s.vocals(&mix, &|p| eprint!("\r{:.0}%", p * 100.0), &cancel).unwrap();
    eprintln!("\nseparated {:.1}s of audio in {:.1}s", mix.len() as f32 / 2.0 / 44100.0, t.elapsed().as_secs_f32());
    let bytes: Vec<u8> = v.iter().flat_map(|x| x.to_le_bytes()).collect();
    std::fs::write(&args[2], bytes).unwrap();
}
