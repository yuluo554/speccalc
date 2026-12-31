//! In-process benchmark driver used by \`harness/bench_harness.py\`.
//!
//! * \`--mode inproc --n N --argv '<json array>'\`: call \`speccalc_core::run\` N times
//!   into a byte sink (Rust twin of Python's in-process \`main(argv)\`).
//! * \`--mode pure --n N --organ <slug> --input <subject> --basis <basis>\`:
//!   parse inputs once, then time only \`pack.evaluate\`.

use organ_core::basis::Basis;
use organ_core::json;
use organ_core::registry::Registry;
use std::hint::black_box;
use std::time::Instant;

fn stats(mut xs: Vec<f64>) -> (f64, f64, f64) {
    xs.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let n = xs.len();
    let median = if n % 2 == 1 {
        xs[n / 2]
    } else {
        (xs[n / 2 - 1] + xs[n / 2]) / 2.0
    };
    let p90 = xs[((n as f64) * 0.9) as usize];
    (median, xs[0], p90)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut mode = String::new();
    let mut n: usize = 40;
    let mut argv_json: Option<String> = None;
    let mut input: Option<String> = None;
    let mut basis_path: Option<String> = None;
    let mut organ: Option<String> = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--mode" => {
                i += 1;
                mode = args[i].clone();
            }
            "--n" => {
                i += 1;
                n = args[i].parse().expect("--n must be an integer");
            }
            "--argv" => {
                i += 1;
                argv_json = Some(args[i].clone());
            }
            "--input" => {
                i += 1;
                input = Some(args[i].clone());
            }
            "--basis" => {
                i += 1;
                basis_path = Some(args[i].clone());
            }
            "--organ" => {
                i += 1;
                organ = Some(args[i].clone());
            }
            other => panic!("unknown argument {other}"),
        }
        i += 1;
    }
    let mut times: Vec<f64> = Vec::with_capacity(n);
    match mode.as_str() {
        "inproc" => {
            let parsed =
                json::parse(argv_json.as_deref().expect("--argv required")).expect("argv json");
            let argv: Vec<String> = parsed
                .as_array()
                .expect("argv must be an array")
                .iter()
                .map(organ_core::json::py_str)
                .collect();
            for _ in 0..2 {
                let mut sink = Vec::with_capacity(8192);
                let _ = speccalc_core::run(&argv, &mut sink);
            }
            for _ in 0..n {
                let mut sink = Vec::with_capacity(8192);
                let t0 = Instant::now();
                let code = speccalc_core::run(&argv, &mut sink).expect("bench argv must succeed");
                let dt = t0.elapsed().as_secs_f64() * 1000.0;
                black_box(code);
                black_box(sink.len());
                times.push(dt);
            }
        }
        "pure" => {
            let subject =
                organ_core::io::read_json_object(input.as_deref().expect("--input required"))
                    .expect("subject json");
            let basis_json = basis_path.as_deref().unwrap_or("");
            let basis = if basis_json.is_empty() {
                Basis::empty()
            } else {
                organ_core::io::load_basis(basis_json).expect("basis")
            };
            let slug = organ.as_deref().expect("--organ required");
            let pack = speccalc_core::registry()
                .get(slug)
                .expect("organ registered");
            for _ in 0..5 {
                let _ = black_box((pack.evaluate)(&subject, &basis));
            }
            for _ in 0..n {
                let t0 = Instant::now();
                let recs = (pack.evaluate)(&subject, &basis).expect("evaluate");
                let dt = t0.elapsed().as_secs_f64() * 1000.0;
                black_box(recs.len());
                times.push(dt);
            }
            let _ = Registry::new();
        }
        other => panic!("unknown mode {other}"),
    }
    let (median, min, p90) = stats(times);
    println!(
        "{{\"mode\":\"{}\",\"n\":{},\"median_ms\":{:.4},\"min_ms\":{:.4},\"p90_ms\":{:.4}}}",
        mode, n, median, min, p90
    );
}
