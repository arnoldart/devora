# Hasil Pengukuran Memori & Ukuran Binary (Fase A–D + Optimasi RAM Idle)

Tanggal pengukuran: 2026-12-23

## Lingkungan

- OS: macOS 26.7.3 (Apple Silicon, aarch64)
- Build: `cargo build --release -p devora-desktop`
- Skenario: data dir terisolasi per pengukuran (`HOME=/tmp/devora-bench-*`), tidak ada service managed yang berjalan
- Alat ukur: `footprint <pid>`, `ps -o pid,rss,vsz,%cpu,comm -p <pid>`, `vmmap`, `heap`, log `UI shown elapsed_ms`

## Ukuran binary & startup

| Metrik | Baseline Tahap 4 | Sesudah Fase A–C + optimasi RAM idle |
|---|---:|---:|
| Ukuran binary release | 32 MB | **16,415,744 bytes (~15.7 MiB)** |
| `__TEXT` | 24.4 MB | **~11.5 MiB** |
| Cold startup (`UI shown elapsed_ms`) | 277 ms | **914–1,120 ms** (target ≤ 2 detik) |

## Memori proses Devora

| Skenario | Footprint | RSS | Catatan |
|---|---:|---:|---|
| Baseline Tahap 0 — femtovg, jendela terbuka | 80 MB | ±99 MB | — |
| Baseline Tahap 0 — software renderer, jendela terbuka | 61 MB | ±118 MB | — |
| Sebelum optimasi RAM idle — jendela terbuka, idle | 62 MB | 131,712 KB | `MALLOC_LARGE` 32 MB |
| Sebelum optimasi RAM idle — background setelah ✕ | 53 MB | 96,320 KB | `MALLOC_LARGE` 32 MB |
| **Sesudah optimasi — jendela terbuka, idle** | **47–49 MB** | 79–112 MB | framebuffer 9.6 MB + AppKit backing store 9.9 MB |
| **Sesudah optimasi — background setelah ✕ (close-to-tray)** | **31 MB** (19–20 MB saat backing store AppKit tidak terbentuk) | 47–106 MB | CPU idle 0.0%, window OS = 0 |

Rincian `footprint` background 31 MB (kondisi tipikal):

| Kategori | Ukuran | Keterangan |
|---|---:|---|
| `MALLOC_SMALL` | 13 MB | ±6.6 MB node live (Slint/winit/AppKit/runtime) + slab cache kosong (termasuk 4 MB `MALLOC_SMALL (empty)`) |
| `MALLOC_LARGE` (empty) | 9,600 KB | backing store AppKit 1920×1280×4 yang sudah di-free, tetapi dicache malloc |
| `__DATA*`, metadata, lain-lain | ±8 MB | binary, page table, CoreAnimation 208 KB, VM_ALLOCATE 384 KB |

Pengamatan tambahan saat background (close-to-tray):
- Jumlah window OS: **0**.
- Komponen `MainWindow` benar-benar di-drop (`Weak<MainWindow>::upgrade()` mengembalikan `None` setelah drop).
- Framebuffer softbuffer (`untagged VM_ALLOCATE` 10 MB) dan backing store CoreAnimation (9.9 MB) hilang setelah window dihancurkan.
- CPU idle: **~0.0%**.

## Selisih optimasi RAM idle

| Metrik | Sebelum (Fase D) | Sesudah | Selisih |
|---|---:|---:|---:|
| Footprint background | 53 MB | 31 MB | **-22 MB (-42%)** |
| RSS background | 96,320 KB | 47–106 MB | bervariasi (shared pages) |
| Footprint jendela terbuka | 62 MB | 47–49 MB | **-13–15 MB (-21–24%)** |
| RSS jendela terbuka | 131,712 KB | 79–112 MB | **-20–53 MB** |

## Akar masalah & perbaikan yang diterapkan

1. **Slint winit hanya menyembunyikan NSWindow di macOS** (`orderOut`) saat hide, sehingga native window, surface softbuffer, dan backing store tetap hidup. Diperbaiki dengan `SLINT_DESTROY_WINDOW_ON_HIDE=1` di `main()` agar backend memanggil `suspend()` dan menghancurkan window + surface.
2. **Komponen `MainWindow` dan native window perlu dihancurkan berurutan.** Close-to-tray menjadwalkan drop komponen lewat timer 0 ms setelah hide, lalu timer 500 ms untuk memberi AppKit satu siklus event loop menyelesaikan teardown backing store.
3. **Malloc macOS menahan blok ≥ 1 MiB** (framebuffer 9.6 MB) dalam cache `MALLOC_LARGE` setelah di-free. Ditambahkan `LargeMmapAllocator` (global allocator khusus macOS di `apps/desktop/src/allocator.rs`): alokasi ≥ 1 MiB dengan alignment ≤ 4096 dilayani langsung via `mmap`/`munmap` sehingga halaman kembali ke OS seketika.
4. **Buffer `tracing_appender::non_blocking` default 128.000 baris (±4.1 MB)** diturunkan menjadi 1.024 baris di `crates/logging/src/lib.rs`.
5. Fase A–C sebelumnya (profil release `opt-level="z"` + LTO + strip, single renderer software, pragma SQLite `cache_size=-512`, `mmap_size=0`, adaptive tick, drop initial state) tetap dipertahankan.

## Kesimpulan & catatan

- Background memory turun dari **53 MB → 31 MB** (kondisi tipikal) dan pada sebagian run **19–20 MB** saat backing store AppKit tidak sempat terbentuk.
- Target PRD RAM idle **≤ 20 MB** **belum tercapai secara andal** (masih 31 MB pada kondisi tipikal).
- Penyebab utama sisa 9.6 MB adalah **backing store AppKit (1920×1280×4) yang sudah di-free tetapi dicache oleh malloc macOS** sebagai region `MALLOC_LARGE (empty)` yang masih resident/dirty. `malloc_zone_pressure_relief(NULL, 0)` pada macOS 26.7.3 mengembalikan 0 dan tidak melepaskannya.
- Kontributor lain: `MALLOC_SMALL` 13 MB (baseline Slint/winit/AppKit + slab cache kosong ±4 MB).
- Langkah lanjutan yang perlu dipertimbangkan bila target ≤ 20 MB harus dicapai andal:
  - Mengevaluasi layer-hosting/custom NSView atau opsi backend Slint/winit agar AppKit tidak membuat backing store terpisah (menghilangkan alokasi 9.6 MB).
  - Memisahkan proses tray/background ringan dari proses UI, atau mengurangi baseline `MALLOC_SMALL`.
