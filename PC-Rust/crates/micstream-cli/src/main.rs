use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use clap::Parser;
use micstream_core::eq::{EqConfig, EqControl};
use micstream_core::protocol::derive_key;
use micstream_core::session::{Session, SessionConfig};

#[derive(Parser, Debug)]
#[command(about = "Receptor MicStream por UDP (Rust)")]
struct Args {
    #[arg(long, default_value_t = 5004)]
    port: u16,
    #[arg(long)]
    password: String,
    #[arg(long)]
    device: Option<String>,
    #[arg(long)]
    output_rate: Option<u32>,
    #[arg(long, default_value_t = 5)]
    blocksize_ms: u32,
    #[arg(long, default_value_t = 3)]
    buffer_packets: usize,
    #[arg(long, default_value_t = 5)]
    max_buffer_packets: usize,
    #[arg(long)]
    no_feedback: bool,
    #[arg(long)]
    rcvbuf: Option<usize>,
    #[arg(long)]
    ring_slots: Option<usize>,
    #[arg(long)]
    net_stats: bool,
    #[arg(long)]
    raw: bool,
    /// Preset de EQ (flat, voz, podcast, musica, graves, agudos) o ruta JSON.
    #[arg(long)]
    eq: Option<String>,
    /// Ajusta el preamp del EQ (dB).
    #[arg(long)]
    eq_preamp: Option<f32>,
    /// Desactiva el EQ aunque se haya pedido con --eq.
    #[arg(long)]
    no_eq: bool,
}

fn print_stats(stats: &micstream_core::SessionStats) {
    let c = &stats.counters;
    let estado = if c.active { "ACTIVO" } else { "IDLE" };
    print!(
        "\r[{estado}] recibidos={} ({:.0}/s) auth_errors={} perdidos={} dup={} \
underruns={} (idle={}) oculto={}ms buffer={}/{} loss={}bp \
cola={}ms buf={}ms lat(sent_ms)={}ms(min={} avg={} max={}) speed={:+}ppm deriva={:+}ppm      ",
        c.received,
        c.recv_rate,
        c.auth_errors,
        c.dropped,
        c.duplicates,
        c.underruns,
        c.underruns_idle,
        c.concealed_ms,
        c.buffer,
        c.jitter_fill,
        c.loss_bp,
        c.latency_cola_ms,
        c.latency_buffer_ms,
        c.latency_last,
        c.latency_min,
        c.latency_avg,
        c.latency_max,
        c.speed_ppm,
        c.recv_ppm
    );
    use std::io::Write;
    let _ = std::io::stdout().flush();
}

fn print_net(stats: &micstream_core::SessionStats) {
    println!(
        "\nanillo={}/{} pico={} lleno={} grande={} espera={:.2}ms(max {:.2}) | rcvbuf={}KB dren={:.2}us/pkt lote_max={} errores={}",
        stats.ring.depth,
        stats.ring.slots,
        stats.ring.peak_depth,
        stats.ring.dropped_full,
        stats.ring.dropped_oversize,
        stats.ring.wait_ms_avg,
        stats.ring.wait_ms_max,
        stats.net.rcvbuf / 1024,
        stats.net.drain_us,
        stats.net.batch_max,
        stats.net.recv_errors
    );
}

fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();
    let args = Args::parse();
    let mut eq_cfg = if args.no_eq {
        None
    } else {
        match args.eq.as_deref() {
            Some(value) => {
                let mut cfg = EqConfig::from_name_or_path(value).ok_or_else(|| {
                    anyhow::anyhow!("ecualizador desconocido o archivo inválido: {value}")
                })?;
                cfg.enabled = true;
                Some(cfg)
            }
            None => None,
        }
    };
    if !args.no_eq {
        if let Some(preamp) = args.eq_preamp {
            let cfg = eq_cfg.get_or_insert_with(|| EqConfig {
                enabled: true,
                ..EqConfig::default()
            });
            cfg.preamp_db = preamp;
            cfg.normalize();
        }
    }
    let eq = eq_cfg.as_ref().map(|cfg| Arc::new(EqControl::new(cfg)));
    let eq_on = eq.is_some();
    let mut cfg = SessionConfig {
        key: derive_key(&args.password),
        port: args.port,
        device: args.device.clone(),
        output_rate: args.output_rate,
        block_ms: args.blocksize_ms,
        initial_fill: args.buffer_packets,
        max_fill: args.max_buffer_packets,
        feedback: !args.no_feedback,
        raw: args.raw,
        eq,
        ..SessionConfig::default()
    };
    if let Some(rcvbuf) = args.rcvbuf {
        cfg.rcvbuf = rcvbuf;
    }
    if let Some(slots) = args.ring_slots {
        cfg.ring_slots = slots;
    }

    let mut session = Session::start(cfg)?;
    println!(
        "Escuchando en UDP :{} → {} ({} Hz){}",
        args.port,
        session.device(),
        session.output_rate(),
        if args.raw {
            " [raw]"
        } else if eq_on {
            " [EQ]"
        } else {
            ""
        }
    );
    println!("Ctrl+C para detener...");

    let stop = Arc::new(AtomicBool::new(false));
    {
        let stop = Arc::clone(&stop);
        ctrlc::set_handler(move || {
            stop.store(true, Ordering::Release);
        })?;
    }

    let mut last_net = std::time::Instant::now();
    while !stop.load(Ordering::Acquire) {
        let stats = session.stats();
        print_stats(&stats);
        if args.net_stats && last_net.elapsed() >= Duration::from_secs(2) {
            last_net = std::time::Instant::now();
            print_net(&stats);
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    println!();
    session.stop();
    Ok(())
}
