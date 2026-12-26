use super::*;

fn run(t: &Terrain, samples: &[Sample], hz: usize) {
    let mut last = None;
    let mut prev = None;
    let mut raw_sum = 0.;
    let mut eye_sum = 0.;
    let mut n = 0;
    let mut held = [None; 2];
    let mut found = 0;
    let mut misses = 0;
    let mut false_cues = 0;
    let mut last_beat = None;
    let mut contacts = 0;
    let mut slide: f64 = 0.;
    let mut gap: f64 = 0.;
    let mut sink: f64 = 0.;
    let mut swing_sink: f64 = 0.;
    let mut lost = 0;
    let mut lines = 0;
    let mut air = 0;
    let mut unsupported = 0;
    let mut highest_skipped = 0;
    let mut last_tread: Option<i32> = None;
    let mut duplicate = 0;
    let mut previous_side = None;
    replay(
        t,
        samples,
        hz,
        |i, e| match e {
            Some(Event::MissedPlant { .. }) => misses += 1,
            Some(Event::Contact { point, foot }) => {
                if previous_side == Some(foot) {
                    duplicate += 1;
                }
                previous_side = Some(foot);
                if let Some(line) = t.flight(point) {
                    let tread = (point.y / line.rise).round() as i32;
                    if let Some(last) = last_tread {
                        highest_skipped = highest_skipped.max((tread - last).abs() - 1);
                    }
                    last_tread = Some(tread);
                }
                contacts += 1;
                if i == 0
                    || samples[i].bottom.with_y(0.) == samples[i - 1].bottom.with_y(0.)
                    || samples[i].travel == Travel::Air
                    || last_beat == Some(i)
                    || !t
                        .floor(point, 0.3, 0.3)
                        .is_some_and(|v| (v - point.y).abs() < 0.001)
                {
                    false_cues += 1;
                }
                last_beat = Some(i);
            }
            Some(Event::Landed) => {
                last_tread = None;
                previous_side = None;
            }
            _ => {}
        },
        |p, f| {
            lines += t.flight(p).is_some() as usize;
            air += f.airborne as usize;
            if let (Some((x, y)), Some((a, b))) = (last, prev) {
                raw_sum += f64::powi((p.y - 2. * x + a) * (hz * hz) as f64, 2);
                eye_sum += f64::powi((f.eye_base.y - 2. * y + b) * (hz * hz) as f64, 2);
                n += 1;
            }
            prev = last;
            last = Some((p.y, f.eye_base.y));
            let pose = f.pose.unwrap();
            unsupported += (!f.airborne && pose.legs.iter().all(|leg| !leg.planted)) as usize;
            for (i, leg) in pose.legs.iter().enumerate() {
                if leg.planted {
                    found += 1;
                    let anchor = held[i].get_or_insert(leg.foot);
                    slide = slide.max(leg.foot.distance(*anchor));
                } else {
                    held[i] = None;
                }
                for d in [-0.094, 0., 0.094] {
                    let sample = leg.foot
                        + glam::DQuat::from_rotation_arc(V::Y, leg.normal) * leg.heading * d;
                    if let Some(h) = t.floor(sample, 0.45, 0.55) {
                        if leg.planted {
                            gap = gap.max(sample.y - h);
                            sink = sink.max(h - sample.y);
                        } else {
                            swing_sink = swing_sink.max(h - sample.y);
                        }
                    } else if leg.planted {
                        lost += 1;
                    }
                }
            }
        },
    );
    println!("{hz},{:.2},{:.2},{:.3},{:.3},{:.3},{:.3},{contacts},{misses},{false_cues},{found},{lost},{lines},{air},{unsupported},{highest_skipped},{duplicate},{}",(raw_sum/n as f64).sqrt(),(eye_sum/n as f64).sqrt(),100.*sink,100.*gap,100.*slide,100.*swing_sink,n+2);
}

pub fn suite() {
    println!("course,mode,speed,hz,raw_rms,eye_rms,sink_cm,gap_cm,slide_cm,swing_sink_cm,contacts,misses,false_cues,held,lost,line_frames,air_frames,no_lock_frames,max_skipped,duplicates,frames");
    for mode in [
        "up", "down", "diagonal", "stop", "turn", "jump", "curb", "flat", "ramp", "spiral",
    ] {
        let name = match mode {
            "curb" | "flat" | "ramp" | "spiral" => mode,
            _ => "18-30",
        };
        let t = Terrain::new(course(name));
        for speed in [1.2, 3., 6.] {
            let trace = read(&generate(name, mode, speed), name, mode, speed);
            for hz in [30, 60, 144] {
                print!("{name},{mode},{speed},");
                run(&t, &trace, hz);
            }
        }
    }
    let t = Terrain::new(course("18-30"));
    let trace = read(&generate("18-30", "up", 1.2), "18-30", "up", 1.2);
    for count in [1, 100, 300] {
        for hz in [30, 60, 144] {
            let mut timings = vec![];
            for _ in 0..5 {
                let mut actors: Vec<_> = (0..count)
                    .map(|_| Walker::with_legs(0.91).unwrap())
                    .collect();
                let mut next = 0;
                let start = Instant::now();
                for (i, s) in trace.iter().enumerate() {
                    for actor in &mut actors {
                        black_box(actor.advance(&t, s.bottom, s.travel));
                    }
                    while next * 1000 <= i * 16 * hz {
                        let alpha = 1. + next as f64 / (DT * hz as f64) - i as f64;
                        for actor in &actors {
                            black_box(actor.frame(&t, alpha));
                        }
                        next += 1;
                    }
                }
                timings.push(start.elapsed().as_secs_f64() * 1e6 / next as f64);
            }
            timings.sort_by(f64::total_cmp);
            eprintln!("{count},{hz},{:.1}", timings[2]);
        }
    }
}
