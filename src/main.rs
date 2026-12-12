mod app;
mod doc;
mod io;
mod kernel;
mod math;
mod render;
// Sketch mode is its first caller outside the tests.
#[cfg_attr(not(test), expect(dead_code))]
mod sketch;
#[cfg(test)]
mod tests;
mod ui;

use std::time::Instant;

use winit::event_loop::EventLoop;

const USAGE: &str = "usage: cad [--bench] [--monitor <index>] [--background]";

fn main() {
    let launch = Instant::now();
    let mut bench = None;
    let mut window = app::WindowPlacement::default();
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--bench" => bench = Some(app::Bench::new(launch)),
            "--monitor" => match args.next().and_then(|i| i.parse().ok()) {
                Some(i) => window.monitor = Some(i),
                None => fail("--monitor needs a monitor index"),
            },
            "--background" => window.background = true,
            arg => fail(&format!("unknown argument {arg:?}")),
        }
    }

    let event_loop = EventLoop::with_user_event().build().unwrap();
    let mut app = app::App::new(bench, window, event_loop.create_proxy());
    event_loop.run_app(&mut app).unwrap();
    if let Some(bench) = app.into_bench() {
        std::process::exit(bench.finish());
    }
}

fn fail(message: &str) -> ! {
    eprintln!("cad: {message}; {USAGE}");
    std::process::exit(2);
}
