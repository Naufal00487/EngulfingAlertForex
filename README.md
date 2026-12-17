# Engulfing Alert Forex

A Telegram bot that watches 15 forex pairs on the **4H** timeframe and sends an alert when an entry condition is met,
including the order type and entry price. Detection combines engulfing candles with support/resistance (SNR)
levels read from candle body closes, using a different method for *trend* months and *consolidation* months.

Written in Rust. Price data comes from [biquote.io](https://biquote.io) (1H bars resampled to 4H).

> **Disclaimer.** This is a notification tool, not financial advice. Signal accuracy is not guaranteed and forex
> trading carries a high risk of loss; use it at your own risk. Check biquote.io's terms of service before
> relying on its data.

> **Language note.** Telegram messages, log output and CLI output are in Indonesian.

## Features

- Scans 15 pairs on every 4H candle close (anchored at 17:00 New York time, DST-aware).
- Per-month method from `seasonality.csv`: CONSOLIDATION or TREND for each pair.
- SNR detection from candle body closes, 60-day lookback, with fake-out handling.
- Telegram alerts with order type (STOP / LIMIT) and entry price.
- Multi-user: every chat turns pairs on and off independently with bot commands.
- On-disk candle cache, so SNR history keeps growing even though the data source only keeps a few days.
- `check-history` CLI to inspect signals and current SNR levels on real data without sending anything.

## Installation

Requires stable Rust (tested on 1.97) and a bot token from [@BotFather](https://t.me/BotFather).

```bash
git clone https://github.com/Naufal00487/EngulfingAlertForex.git
cd EngulfingAlertForex
cargo build --release
cp .env.example .env     # fill in TELEGRAM_TOKEN and CHAT_IDS
./target/release/engulfing-bot
```

Run it from the project folder: the bot reads `.env` and `seasonality.csv` from the working directory and writes
`bot_state.json` and `candles_cache.json` there. To run from elsewhere, set `STATE_FILE`, `CACHE_FILE` and
`SEASONALITY_FILE` to full paths.

### Configuration

Set through environment variables or a `.env` file.

| Variable | Required | Description |
|---|---|---|
| `TELEGRAM_TOKEN` | yes | Bot token from BotFather |
| `CHAT_IDS` | yes | Comma-separated chat IDs allowed to use the bot. The first one is the owner and receives the startup message |
| `REQUIRE_SNR` | no | `false` for simple mode: engulfing + body filter only, no SNR (default `true`) |
| `STATE_FILE` | no | Default `bot_state.json` |
| `CACHE_FILE` | no | Default `candles_cache.json` |
| `SEASONALITY_FILE` | no | Default `seasonality.csv` |
| `LOG_LEVEL` | no | Default `info` |

The token is never written in code and is redacted from logs and error messages. Never commit `.env`.

### Running as a service (systemd)

```ini
[Unit]
Description=Engulfing Alert Forex
After=network-online.target

[Service]
User=USER
WorkingDirectory=/path/to/project
ExecStart=/path/to/project/target/release/engulfing-bot
Restart=always
RestartSec=10

[Install]
WantedBy=multi-user.target
```

## Telegram commands

| Command | Description |
|---|---|
| `/on eurusd`, `/on all` | Turn alerts on for a pair, for all pairs, or for one currency (e.g. `jpy`) |
| `/off eurusd,gbpusd` | Turn alerts off for pairs |
| `/status` | Show which pairs are ON and OFF |
| `/id` | Show your Telegram ID |
| `/help` | Help |

Chats that are not in `CHAT_IDS` can only use `/id`. When the bot runs in an interactive terminal, `/r text` replies
to the last chat that wrote in, and `/reply ID text` sends to a specific chat.

## check-history

```bash
./target/release/check-history eurusd              # signals from the last 7 days
./target/release/check-history jpy --range 60d     # all JPY pairs, 60 days
./target/release/check-history eurusd -v           # also show rejected candidates with the reason
./target/release/check-history eurusd --snr        # support and resistance in effect right now
./target/release/check-history eurusd --candles 12 # last 12 candles, to compare against a chart
```

With no pair given, all pairs are checked. No Telegram token needed.

## Detection rules

### Engulfing (CONSOLIDATION months)

The signal candle's body is larger than the biggest body of the two previous candles, and its close passes the edge
of both candles' bodies. The remaining body (body x 0.5) must reach a per-pair minimum in pips.

### SNR levels

- Levels come from candle **body closes**, never wicks. Resistance from the close of bullish candles, support from
  the close of bearish candles.
- Closes closer than the pair's distance merge into one level: EURGBP, AUDUSD, NZDUSD, USDCHF = 10 pips;
  AUDJPY, CADJPY, GBPUSD, NZDJPY, USDCAD, EURUSD = 15 pips; CHFJPY, EURJPY, EURNZD, GBPJPY, USDJPY = 20 pips.
- Priority: most touches, then newest, then outermost. A single touch is already valid.
- Lookback is about 60 days.
- A level dies when a candle body closes beyond it, unless it is a **fake-out**: price closes back inside within
  6 candles of 4H.
- A touch means the wick or body actually reaches the line, with no tolerance.

### Method per month

Uptrend and Downtrend labels are treated the same and read as **TREND**.

- **CONSOLIDATION**: needs an engulfing candle plus SNR confirmation on the 3 pattern candles (bullish checks
  support, bearish checks resistance). At least 50% of the signal candle's body must lie on the range side of the
  line. Order type is **LIMIT**.
- **TREND**: engulfing is not used. An alert is sent as soon as the 4H candle that just closed touches an SNR line
  (upper or lower). Direction follows the candle colour (bullish = BUY, bearish = SELL; dojis are skipped). Order
  type is **STOP**. Only the first touch alerts; it does not repeat while following candles keep hugging the same line.

### Entry price

Entry = reference +/- the pair's distance. The reference is the signal candle's close when the close is outside the
SNR, or the SNR line when the close is inside it. Stop loss and take profit are not included.

In TREND months the entry can end up on the wrong side of the close (for example a candle bounces off support and
closes far above it, so the buy stop sits below the current price). The alert is still sent, with a warning line.

## seasonality.csv

Rows are months, columns are pairs, cells hold `Konsolidasi`, `Uptrend` or `Downtrend` (`Sideways` also counts as
consolidation; a trailing note such as `Uptrend (+0.7%)` is fine). Example:

```csv
Bulan,AUDUSD,EURGBP,...
Januari,Konsolidasi,Downtrend,...
```

The delimiter can be a comma, semicolon or tab. A month can be a number (1-12) or a name; only the first three
letters are read, so both Indonesian (`Januari`, `Mei`, `Agustus`) and English (`January`, `May`, `August`) names work.
Rows or cells that cannot be read are reported in the startup message, and those pair/month combinations send no
alerts. The bundled file is only an example; replace it with your own analysis.

## Data history

biquote.io only keeps a few days of 1H bars. The bot requests 1500 bars, falls back to 168 if that fails, and retries
the large request every 6 hours. Candles are stored in `candles_cache.json` (kept for 75 days), so SNR history fills
up gradually to about 60 days. Do not delete that cache. While history is short, the startup message says so and SNR
levels may be incomplete.

## Project layout

```
src/main.rs                bot (entry point)
src/bin/check_history.rs   check-history CLI
src/bot.rs                 per-candle scan flow
src/snr.rs                 SNR levels, confirmation, entry price
src/detect.rs              engulfing detection and body filter
src/data.rs                biquote client and 1H -> 4H resampling
src/telegram.rs            Telegram client (send, polling)
src/commands.rs            Telegram and terminal commands
src/seasonality.rs         seasonality.csv parser
src/store.rs               candle cache
src/state.rs               per-user pair ON/OFF
src/history.rs             check-history logic
tests/fuzz.rs              randomized property tests for the SNR logic
```

The core logic (detection, SNR, seasonality, cache) never touches the network. The data and Telegram clients sit
behind traits, so the whole bot flow is tested with synthetic data.

## Testing

```bash
cargo test
cargo clippy --all-targets
cargo fmt --check
cargo test --release --test fuzz -- --ignored   # randomized SNR property tests (slower)
```
