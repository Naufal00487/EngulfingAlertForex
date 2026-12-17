# Engulfing Alert Forex

Bot Telegram yang memantau 15 pair forex pada candle **4H** dan mengirim alert ketika kondisi entry terpenuhi,
lengkap dengan jenis order dan harga entry. Deteksi memakai pola engulfing dan level support/resistance (SNR)
yang dibaca dari close body candle, dengan metode yang berbeda untuk bulan *trend* dan bulan *konsolidasi*.

Ditulis dengan Rust. Data harga dari [biquote.io](https://biquote.io) (1H, di-resample jadi 4H).

> **Disclaimer.** Proyek ini alat bantu notifikasi, bukan saran investasi atau keuangan. Tidak ada jaminan
> akurasi sinyal. Trading forex berisiko tinggi; gunakan dengan risiko sendiri. Cek ketentuan layanan biquote.io
> sebelum memakai datanya.

## Fitur

- Scan 15 pair setiap candle 4H close (anchor 17:00 New York, mengikuti DST).
- Metode per bulan dari `seasonality.csv`: KONSOLIDASI atau TREND untuk tiap pair.
- Deteksi level SNR dari close body, lookback 60 hari, dengan aturan fake out.
- Alert Telegram dengan jenis order (STOP / LIMIT) dan harga entry.
- Multi pengguna: tiap chat bisa menyalakan dan mematikan pair sendiri lewat perintah.
- Cache candle di disk, jadi riwayat SNR bertambah meski sumber data hanya menyimpan beberapa hari.
- CLI `check-history` untuk memeriksa sinyal dan level SNR dari data asli tanpa mengirim apa pun.

## Instalasi

Butuh Rust stable (dites di 1.97) dan token bot dari [@BotFather](https://t.me/BotFather).

```bash
git clone <url-repo-ini>
cd <folder-repo>
cargo build --release
cp .env.example .env     # isi TELEGRAM_TOKEN dan CHAT_IDS
./target/release/engulfing-bot
```

Jalankan dari folder proyek: bot membaca `.env` dan `seasonality.csv` dari folder kerja, serta menulis
`bot_state.json` dan `candles_cache.json` di sana. Dari folder lain, atur `STATE_FILE`, `CACHE_FILE`, dan
`SEASONALITY_FILE` dengan path lengkap.

### Konfigurasi

Diisi lewat environment variable atau file `.env`.

| Variabel | Wajib | Keterangan |
|---|---|---|
| `TELEGRAM_TOKEN` | ya | Token bot dari BotFather |
| `CHAT_IDS` | ya | ID chat yang boleh memakai bot, dipisah koma. ID pertama adalah pemilik dan menerima pesan startup |
| `REQUIRE_SNR` | tidak | `false` untuk mode sederhana: engulfing + filter body saja, tanpa SNR (default `true`) |
| `STATE_FILE` | tidak | Default `bot_state.json` |
| `CACHE_FILE` | tidak | Default `candles_cache.json` |
| `SEASONALITY_FILE` | tidak | Default `seasonality.csv` |
| `LOG_LEVEL` | tidak | Default `info` |

Token tidak pernah ditulis di kode dan disensor dari log dan pesan error. Jangan commit `.env`.

### Menjalankan sebagai service (systemd)

```ini
[Unit]
Description=Engulfing Alert Forex
After=network-online.target

[Service]
User=USER
WorkingDirectory=/path/ke/folder-proyek
ExecStart=/path/ke/folder-proyek/target/release/engulfing-bot
Restart=always
RestartSec=10

[Install]
WantedBy=multi-user.target
```

## Perintah Telegram

| Perintah | Fungsi |
|---|---|
| `/on eurusd` , `/on all` | Nyalakan alert pair (atau semua pair, atau satu mata uang, misal `jpy`) |
| `/off eurusd,gbpusd` | Matikan alert pair |
| `/status` | Lihat pair ON dan OFF |
| `/id` | Lihat ID Telegram |
| `/help` | Bantuan |

Chat yang tidak ada di `CHAT_IDS` hanya bisa memakai `/id`. Bila bot dijalankan di terminal interaktif,
`/r teks` membalas chat terakhir yang masuk dan `/reply ID teks` mengirim ke chat tertentu.

## check-history

```bash
./target/release/check-history eurusd              # sinyal 7 hari terakhir
./target/release/check-history jpy --range 60d     # semua pair JPY, 60 hari
./target/release/check-history eurusd -v           # tampilkan juga kandidat yang gagal beserta alasannya
./target/release/check-history eurusd --snr        # resistance dan support yang berlaku sekarang
./target/release/check-history eurusd --candles 12 # 12 candle terakhir, untuk dicocokkan dengan chart
```

Tanpa nama pair, semua pair diperiksa. Tidak butuh token Telegram.

## Aturan deteksi

### Engulfing (bulan KONSOLIDASI)

Body candle sinyal lebih besar dari body terbesar dua candle sebelumnya, dan close-nya melewati tepi body
kedua candle itu. Sisa body (body x 0,5) harus mencapai batas pips per pair.

### Level SNR

- Level dibentuk dari **close body**, bukan wick. Resistance dari close candle bullish, support dari close candle bearish.
- Close yang berjarak kurang dari jarak pair dihitung satu level: EURGBP, AUDUSD, NZDUSD, USDCHF = 10 pips;
  AUDJPY, CADJPY, GBPUSD, NZDJPY, USDCAD, EURUSD = 15 pips; CHFJPY, EURJPY, EURNZD, GBPJPY, USDJPY = 20 pips.
- Prioritas: paling banyak disentuh, lalu paling baru, lalu paling luar. Satu sentuhan sudah valid.
- Lookback sekitar 60 hari.
- Level gugur bila ada close body di luar level, kecuali **fake out**: close kembali ke dalam dalam 6 candle 4H.
- Sentuh berarti wick atau body benar-benar mencapai garis, tanpa toleransi.

### Metode per bulan

Label Uptrend dan Downtrend diperlakukan sama sebagai **TREND**.

- **KONSOLIDASI**: butuh engulfing dan konfirmasi SNR pada 3 candle pola (bullish cek support, bearish cek
  resistance). Minimal 50% body candle sinyal harus berada di sisi range dari garis. Order **LIMIT**.
- **TREND**: engulfing tidak dipakai. Alert dikirim begitu candle 4H yang baru close menyentuh garis SNR
  (atas atau bawah). Arah mengikuti warna candle (bullish = BUY, bearish = SELL; doji dilewati). Order **STOP**.
  Hanya sentuhan pertama yang dikirim, tidak diulang selama candle berikutnya masih menempel di garis yang sama.

### Harga entry

Entry = referensi +/- jarak pair. Referensi adalah close candle sinyal bila close berada di luar SNR, atau
garis SNR bila close berada di dalam SNR. Stop loss dan take profit tidak disertakan.

Pada bulan TREND, entry bisa jatuh di sisi yang salah dari close (mis. candle mantul dari support lalu close
jauh di atasnya, sehingga buy stop berada di bawah harga). Alert tetap dikirim dengan baris peringatan.

## seasonality.csv

Baris = bulan, kolom = pair, isi `Konsolidasi`, `Uptrend`, atau `Downtrend`. Contoh:

```csv
Bulan,AUDUSD,EURGBP,...
Januari,Konsolidasi,Downtrend,...
```

Pemisah koma, titik koma, atau tab; nama bulan panjang, pendek, atau angka. Baris atau sel yang tidak terbaca
dilaporkan di pesan startup, dan pair/bulan tersebut tidak mengirim alert. Isi file ini perlu diperbarui
mengikuti analisis masing-masing; nilai bawaan hanyalah contoh.

## Riwayat data

biquote.io hanya menyimpan beberapa hari bar 1H. Bot meminta 1500 bar, turun ke 168 bila gagal, lalu mencoba
lagi tiap 6 jam. Candle disimpan di `candles_cache.json` (disimpan 75 hari), sehingga riwayat SNR terisi
bertahap hingga sekitar 60 hari. Jangan hapus cache itu. Selama riwayat masih pendek, pesan startup memberi
tahu dan level SNR bisa belum lengkap.

## Struktur proyek

```
src/main.rs                bot (entry point)
src/bin/check_history.rs   CLI check-history
src/bot.rs                 alur scan per candle close
src/snr.rs                 level SNR, konfirmasi, harga entry
src/detect.rs              deteksi engulfing dan filter body
src/data.rs                klien biquote dan resample 1H -> 4H
src/telegram.rs            klien Telegram (kirim, polling)
src/commands.rs            perintah Telegram dan terminal
src/seasonality.rs         parser seasonality.csv
src/store.rs               cache candle
src/state.rs               ON/OFF pair per pengguna
src/history.rs             logika check-history
tests/fuzz.rs              uji properti acak untuk logika SNR
```

Logika murni (deteksi, SNR, seasonality, cache) tidak menyentuh jaringan. Klien data dan Telegram ada di balik
trait, jadi seluruh alur bot dites dengan data buatan.

## Pengujian

```bash
cargo test
cargo clippy --all-targets
cargo fmt --check
cargo test --release --test fuzz -- --ignored   # uji properti acak untuk logika SNR (lebih lama)
```
