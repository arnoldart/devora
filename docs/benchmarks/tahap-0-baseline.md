# Baseline Tahap 0 — Cold Startup & RAM Idle

Tanggal pengukuran: 2026-12-21

## Lingkungan

- OS: macOS 26.7.3 (Apple Silicon, aarch64)
- Toolchain: Rust 1.100.1, Cargo 1.100.1
- GUI: Slint 1.19.1 (backend winit, renderer default femtovg)
- Build: `cargo build --release -p devora-desktop`
- Skenario: jendela utama terbuka di halaman Dashboard, tidak ada service berjalan, data dir default
  (`~/Library/Application Support/devora`).

## Hasil

| Metrik | Target PRD 9.1 | Hasil baseline |
|---|---|---|
| Cold startup (`main()` sampai `ui.show()` selesai) | ≤ 2 detik | **277 ms** |
| RAM idle — renderer default (femtovg), footprint | ≤ 20 MB (stretch < 10 MB) | **80 MB** (RSS ± 99 MB) |
| RAM idle — `SLINT_BACKEND=winit-software`, footprint | ≤ 20 MB (stretch < 10 MB) | **61 MB** (RSS ± 118 MB) |
| CPU idle (observasi 10 detik) | < 1% rata-rata | **0.0%** |

Catatan metode:

- Startup diukur dari log `UI shown elapsed_ms` (instrumentasi `Instant` di `apps/desktop/src/main.rs`)
  pada satu cold launch. Pengukuran berulang dilakukan pada benchmark Tahap 4.
- Footprint diambil dengan `footprint <pid>`; RSS dengan `ps -o rss=` setelah idle ±10 detik.
- Pengukuran idle 5 menit, lintas OS, dan perbandingan renderer formal (FemtoVG/Skia/Software)
  tetap menjadi bagian benchmark Tahap 4 sesuai PRD 9.1.

## Temuan

- Startup sudah jauh di bawah target.
- RAM idle masih jauh di atas target ≤ 20 MB. Pada renderer default, footprint didominasi
  `IOSurface` (±38 MB) dan `Owned physical footprint (graphics)` (±14 MB), yaitu backing store
  jendela/graphics; `MALLOC_SMALL` ±15 MB. Renderer software menurunkan footprint ke ±61 MB
  (didominasi `MALLOC_LARGE` ±32 MB untuk buffer frame), dengan trade-off CPU saat repaint.
- Optimasi memori dan pemilihan renderer final akan diputuskan pada Tahap 4 berdasarkan
  benchmark yang lebih lengkap.
