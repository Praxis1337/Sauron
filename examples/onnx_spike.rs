//! Spike: can tract run a face model, how fast, and does it agree with
//! onnxruntime? Reads a raw little-endian f32 input, writes every output as
//! raw f32 next to it, and prints the timing.
//!
//! `cargo run --release --example onnx_spike -- <model.onnx> <n,c,h,w> <input.f32> <out-prefix> [runs]`
use std::{env, fs, time::Instant};
use tract_onnx::prelude::*;

fn main() -> TractResult<()> {
    let args: Vec<String> = env::args().skip(1).collect();
    let [model, shape, input, out, rest @ ..] = &args[..] else {
        eprintln!("usage: onnx_spike <model.onnx> <n,c,h,w> <input.f32> <out-prefix> [runs]");
        std::process::exit(2);
    };
    let runs: usize = rest.first().map_or(10, |r| r.parse().unwrap());
    let shape: Vec<usize> = shape.split(',').map(|s| s.parse().unwrap()).collect();

    let start = Instant::now();
    let onnx = tract_onnx::onnx();
    let mut proto = onnx.proto_model_for_read(&mut fs::File::open(model)?)?;
    if let Some(graph) = proto.graph.as_mut() {
        graph.value_info.clear();
        for output in graph.output.iter_mut() {
            output.r#type = None;
        }
    }
    let plan = onnx
        .model_for_proto_model(&proto)?
        .with_input_fact(0, f32::fact(&shape).into())?
        .into_optimized()?
        .into_runnable()?;
    println!(
        "load+optimise: {:.0} ms",
        start.elapsed().as_secs_f64() * 1e3
    );

    let bytes = fs::read(input)?;
    let data: Vec<f32> = bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|c| f32::from_le_bytes(*c))
        .collect();
    let tensor: Tensor = tract_ndarray::ArrayD::from_shape_vec(shape.clone(), data)?.into();

    let mut times = Vec::new();
    let mut outputs = None;
    for _ in 0..runs.max(1) {
        let t = Instant::now();
        let result = plan.run(tvec!(tensor.clone().into()))?;
        times.push(t.elapsed().as_secs_f64() * 1e3);
        outputs = Some(result);
    }
    let first = times[0];
    times.sort_by(f64::total_cmp);
    println!(
        "run: first {:.1} ms, median {:.1} ms, best {:.1} ms over {} runs",
        first,
        times[times.len() / 2],
        times[0],
        times.len()
    );
    for (i, o) in outputs.unwrap().iter().enumerate() {
        let view = o.to_array_view::<f32>()?;
        println!("output {i}: shape {:?}", view.shape());
        let raw: Vec<u8> = view.iter().flat_map(|v| v.to_le_bytes()).collect();
        fs::write(format!("{out}.{i}.f32"), raw)?;
    }
    Ok(())
}
