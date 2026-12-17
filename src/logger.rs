use log::{Level, LevelFilter, Log, Metadata, Record};

struct Logger {
    max: LevelFilter,
}

impl Log for Logger {
    fn enabled(&self, m: &Metadata) -> bool {
        m.level() <= self.max
    }

    fn log(&self, r: &Record) {
        if !self.enabled(r.metadata()) {
            return;
        }
        let level = match r.level() {
            Level::Error => "ERROR",
            Level::Warn => "WARNING",
            Level::Info => "INFO",
            Level::Debug => "DEBUG",
            Level::Trace => "TRACE",
        };
        eprintln!(
            "{} | {} | {}",
            chrono::Local::now().format("%Y-%m-%d %H:%M:%S"),
            level,
            r.args()
        );
    }

    fn flush(&self) {}
}

pub fn init() {
    let max = match std::env::var("LOG_LEVEL").unwrap_or_default().to_lowercase().as_str() {
        "error" => LevelFilter::Error,
        "warn" | "warning" => LevelFilter::Warn,
        "debug" => LevelFilter::Debug,
        "trace" => LevelFilter::Trace,
        _ => LevelFilter::Info,
    };
    static LOGGER: std::sync::OnceLock<Logger> = std::sync::OnceLock::new();
    let logger = LOGGER.get_or_init(|| Logger { max });
    if log::set_logger(logger).is_ok() {
        log::set_max_level(max);
    }
}
