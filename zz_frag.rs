
/// Scratch: where a jump in a movie in fragments fails, and what Media Foundation says of it.
#[test]
#[ignore = "scratch"]
fn zz_fragments() {
    let folder = std::path::PathBuf::from(std::env::var_os("BAE_FRAG").unwrap());
    let mut names: Vec<_> = std::fs::read_dir(folder).unwrap().map(|e| e.unwrap().path()).collect();
    names.retain(|p| p.extension().is_some_and(|e| e == "mp4"));
    names.sort();
    let number = |frame: &CpuFrame| {
        (0..8).fold(0_i64, |n, bit| n * 2 + i64::from(frame.pixel_f32(frame.width * (2 * bit + 1) / 16, frame.height / 4)[1] > 0.5))
    };
    for path in names {
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let mut source = match Source::open_with_hardware(&path, false) {
            Ok(source) => source,
            Err(e) => {
                println!("FRAG {name}: does not open: {e:?}");
                continue;
            }
        };
        let count = source.info.video.as_ref().unwrap().frame_count.unwrap() as i64;
        let keys = source.keyframes().to_vec();
        println!("FRAG {name}: {count} at {:?}, start {}, {:?}, keys {keys:?}", source.rate, source.start, source.times);
        let ask = |source: &mut Source, index: i64| match source.decode_cpu(&FrameRequest::new(index)) {
            Ok(frame) if number(&frame) == index => format!("{index} ok"),
            Ok(frame) => format!("{index} SHOWS {}", number(&frame)),
            Err(e) => format!("{index} ERR {}", e.to_string().replace(&path.display().to_string(), "..")),
        };
        let bad = |all: Vec<String>| {
            let wrong: Vec<_> = all.iter().filter(|t| !t.ends_with("ok")).cloned().collect();
            format!("{} of {} are not right; {}", wrong.len(), all.len(), wrong.iter().take(6).cloned().collect::<Vec<_>>().join("; "))
        };
        let on = (0..count).map(|i| ask(&mut source, i)).collect();
        println!("FRAG {name}: from the start: {}", bad(on));
        let jumps = [60, 10, 49, 50, 51, 99, 100, 101, 125, 199, 249, 120, 30, 0, 1, 2, 200].map(|i| i % count);
        let same: Vec<_> = jumps.iter().map(|&i| ask(&mut source, i)).collect();
        println!("FRAG {name}: jumps, one decoder: {}", same.join("; "));
        let fresh: Vec<_> = jumps[..12].iter().map(|&i| {
            let mut source = Source::open_with_hardware(&path, false).unwrap();
            source.next = None;
            ask(&mut source, i)
        }).collect();
        println!("FRAG {name}: jumps, a new decoder for each: {}", fresh.join("; "));
        // The reader alone, by its address and as a stream.
        let long = std::path::PathBuf::from(format!(r"\\?\{}", path.display()));
        for (way, path) in [("address", &path), ("stream", &long)] {
            let source = match Source::open_with_hardware(path, false) {
                Ok(source) => source,
                Err(e) => {
                    println!("FRAG {name}: {way}: {e:?}");
                    continue;
                }
            };
            let reader = &source.reader;
            // SAFETY: a live reader, used on this thread alone.
            unsafe {
                let of = |key: &GUID| reader.GetPresentationAttribute(MF_SOURCE_READER_MEDIASOURCE.0 as u32, key);
                let can = of(&MF_SOURCE_READER_MEDIASOURCE_CHARACTERISTICS).ok().and_then(|v| u32::try_from(&v).ok());
                let long = of(&MF_PD_DURATION).ok().and_then(|v| i64::try_from(&v).ok().or_else(|| u64::try_from(&v).ok().map(|v| v as i64)));
                println!("FRAG {name}: {way}: characteristics {can:x?}, length {long:?}");
                let mut said = Vec::new();
                for ms in [2000_i64, 5000, 1960, 2040, 4000, 4080, 8000, 9900, 3000, 1000, 40, 0] {
                    let began = Instant::now();
                    let first = match reader.SetCurrentPosition(&GUID::zeroed(), &(ms * 10_000).into()) {
                        Err(e) => format!("position {:08x} {}", e.code().0, e.message()),
                        Ok(()) => {
                            let (mut flags, mut pts, mut sample) = (0, 0, None);
                            loop {
                                match reader.ReadSample(VIDEO, 0, None, Some(&mut flags), Some(&mut pts), Some(&mut sample)) {
                                    Err(e) => break format!("read {:08x} {}", e.code().0, e.message()),
                                    Ok(()) if sample.is_some() => break format!("{} ms", pts / 10_000),
                                    Ok(()) if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 => break "the end".into(),
                                    Ok(()) => {}
                                }
                            }
                        }
                    };
                    said.push(format!("{ms}: {first} ({:.0})", began.elapsed().as_secs_f64() * 1e3));
                }
                println!("FRAG {name}: {way}: {}", said.join("; "));
            }
        }
    }
}
