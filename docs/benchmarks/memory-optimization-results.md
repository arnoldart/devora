# Hasil Pengukuran Memori & Ukuran Binary (Fase A–D)

Tanggal pengukuran: 2026-12-23

## Lingkungan

- OS: macOS 26.7.3 (Apple Silicon, aarch64)
- Build: `cargo build --release -p devora-desktop`
- Skenario: data dir default (`~/Library/Application Support/devora`), tidak ada service managed yang berjalan
- Alat ukur: `footprint <pid>`, `ps -o pid,rss,vsz,%cpu,comm -p <pid>`, log `UI shown elapsed_ms`

## Ukuran binary & startup

| Metrik | Baseline Tahap 4 | Sesudah Fase A–C |
|---|---:|---:|
| Ukuran binary release | 32 MB | **16,100,592 bytes (~15.4 MiB)** |
| `__TEXT` | 24.4 MB | **~11.5 MiB** |
| Cold startup (`UI shown elapsed_ms`) | 277 ms | **859–1069 ms** (target ≤ 2 detik) |

## Memori proses Devora

| Skenario | Footprint | RSS | `MALLOC_LARGE` | `MALLOC_SMALL` |
|---|---:|---:|---:|---:|
| Baseline Tahap 0 — femtovg, jendela terbuka | 80 MB | ±99 MB | — | ±15 MB |
| Baseline Tahap 0 — software renderer, jendela terbuka | 61 MB | ±118 MB | ±32 MB | — |
| **Release sekarang — jendela terbuka, idle 8 detik** | **62 MB** | **131,712 KB (~128.6 MiB)** | 32 MB | 13 MB |
| **Release sekarang — background setelah ✕ (close-to-tray), idle 8–15 detik** | **53 MB** | **96,320 KB (~94.1 MiB)** | 32 MB | 13 MB |

Pengamatan tambahan saat background (close-to-tray):
- Jumlah window OS: **0** (`System Events ... count windows`).
- Komponen `MainWindow` benar-benar di-drop (pada build diagnostik, `Weak<MainWindow>::upgrade()` mengembalikan `None` setelah drop).
- CPU idle: **~0.0–0.1%**.

## Selisih Fase D (close-to-tray)

| Metrik | Jendela terbuka | Background | Selisih |
|---|---:|---:|---:|
| Footprint | 62 MB | 53 MB | **-9 MB (-15%)** |
| RSS | 131,712 KB | 96,320 KB | **-35,392 KB (-27%)** |

## Kesimpulan & catatan

- Target PRD RAM idle **≤ 20 MB** dan stretch **< 10 MB** **belum tercapai** di background (masih 53 MB footprint).
- Penyebab utama: **32 MB `MALLOC_LARGE` tetap tertahan** meskipun `MainWindow` sudah di-drop dan window OS sudah hilang. Ini kemungkinan buffer renderer software/softbuffer atau alokasi backend Slint/winit yang belum dilepas saat komponen dihancurkan.
- Langkah lanjutan yang perlu diinvestigasi: memastikan `WinitWindowAdapter`/surface softbuffer ikut di-drop, atau mengevaluasi pelepasan buffer renderer saat window ditutup.
