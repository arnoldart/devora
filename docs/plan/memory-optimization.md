# Rencana Optimasi Memori & Ukuran Binary Devora

Dokumen ini adalah rencana teknis terperinci untuk menurunkan penggunaan memori Devora dari baseline saat ini (**~80 MB physical footprint / ~100 MB RSS**, binary **32 MB**) menuju penggunaan memori serendah mungkin sesuai target [Devora_PRD_v1.0.md](../../Devora_PRD_v1.0.md) (**≤ 20 MB**, *stretch* **< 10 MB**).

---

## Goal Description

### Akar Masalah Saat Ini (Data Terukur)
Berdasarkan [tahap-0-baseline.md](../benchmarks/tahap-0-baseline.md) serta inspeksi `otool -L`, `size`, dan `Cargo.lock`:

| Komponen | Memori Saat Ini | Penyebab |
|---|---:|---|
| **GPU & Framebuffer (`IOSurface` + graphics)** | **~52 MB** | Jendela Retina 2x (`960×640` → `1920×1280` × multi-buffer `IOSurface` ~38 MB) + konteks OpenGL/FemtoVG + translasi OpenGL→Metal di Apple Silicon (~14 MB). |
| **Kode Binary (`__TEXT` 24.4 MB, file 32 MB)** | **~15–24 MB** *(RSS)* | Tidak ada `[profile.release]` (`lto`, `opt-level`, `strip`), dan `slint = "1.19.1"` memakai *default features* yang mem-bundle **2 renderer sekaligus** (`femtovg` + `software`), tabel Unicode ICU penuh, `resvg`, dll. |
| **Heap (`MALLOC_SMALL`)** | **~15 MB** | Indeks font sistem (`fontdb`/CoreText), alokasi internal `AppKit`/`winit`, dan page cache default SQLite (~2 MB). |
| **Shared macOS Frameworks** | **~20 MB** *(shared RSS)* | 16 framework macOS (`AppKit`, `CoreGraphics`, `OpenGL`, dll.) yang dihitung di RSS tetapi dibagi bersama proses lain. |

### Target Realistis yang Dicapai Rencana Ini
1. **Mode Jendela Terbuka (Aktif):**
   - Ukuran binary release: **32 MB → ~12–18 MB** (`-45%` s.d. `-60%`).
   - Physical footprint aktif: **~80 MB → ~40–55 MB** (menghilangkan beban ganda renderer + OpenGL-over-Metal + mengecilkan `__TEXT` & SQLite cache).
2. **Mode Background / Close-to-Tray (Jendela Ditutup, Service Tetap Terpantau):**
   - Menghancurkan `MainWindow` saat ditutup ke Menu Bar / System Tray membebaskan seluruh `IOSurface` & buffer grafis (~50+ MB).
   - Physical footprint background: **~10–18 MB** (mendekati/mencapai target stretch **10 MB**!).

---

## User Review Required

> [!IMPORTANT]
> **Realitas Teknis macOS Retina vs Target 10 MB:**
> Di macOS Apple Silicon (layar Retina 2x), jendela GUI Slint/winit kosong berukuran `960×640` saja membutuhkan **~32–52 MB** untuk backing framebuffer (`IOSurface` atau `softbuffer`) + `AppKit` + `CoreText`. Artinya:
> - **≤ 10 MB saat jendela GUI terbuka** tidak dapat dicapai oleh stack Slint/winit di macOS.
> - **~10–15 MB saat aplikasi berjalan di background (Menu Bar / System Tray)** *dapat* dicapai karena `MainWindow` dihancurkan dan hanya thread `devora-core` + tray icon yang hidup.

> [!WARNING]
> **Pilihan Renderer Slint (Trade-off RAM vs GPU/CPU):**
> Mengganti renderer default dari `renderer-femtovg` (OpenGL-over-Metal) ke `renderer-software` (`softbuffer`) sudah terbukti di [tahap-0-baseline.md](../benchmarks/tahap-0-baseline.md) menurunkan physical footprint sebesar **~19 MB** (80 MB → 61 MB) dan menghapus ketergantungan `OpenGL.framework` / `glutin` / `glow` / `femtovg`. Trade-off-nya: repaint berat (scroll cepat) memakai CPU alih-alih GPU, namun untuk aplikasi desktop utilitas tanpa animasi berat seperti Devora, CPU idle tetap **0.0%**.

> [!IMPORTANT]
> **Dependensi Baru untuk Fase D (Close-to-Tray):**
> Fase D membutuhkan crate ringan `tray-icon` (bagian dari ekosistem `tauri-apps`, sudah kompatibel dengan `muda` yang kebetulan sudah ada di `Cargo.lock`!). Jika Fase D disetujui, `tray-icon` akan ditambahkan ke `apps/desktop/Cargo.toml` dan diperiksa lisensinya terhadap `deny.toml` (`MIT OR Apache-2.0`).

---

## Open Questions

> [!NOTE]
> Mohon konfirmasi 2 pilihan sebelum eksekusi (atau balas **"lanjut"** untuk memakai opsi default):
> 1. **Renderer default macOS:** apakah ingin langsung beralih ke **`renderer-software`** (hemat ~19 MB + hapus OpenGL/glutin, CPU idle 0.0%) atau tetap **`renderer-femtovg`** dan hanya menghapus renderer ganda? *(Default rencana: **`renderer-software`** sebagai satu-satunya renderer, sambil mengukur perbandingannya.)*
> 2. **Mode Menu Bar / Close-to-Tray (Fase D):** apakah ingin menyertakan fitur **Close-to-Tray** (klik tombol Close jendela menyembunyikan/menghancurkan `MainWindow` ke ikon Menu Bar agar RAM background turun ke ~10–18 MB, dengan menu *Open Devora* & *Quit*)? *(Default rencana: **Ya, sertakan Fase D** karena ini satu-satunya cara mendekati target 10 MB saat idle di background.)*

---

## Proposed Changes

Rencana dibagi menjadi **4 fase berurutan** agar setiap penurunan memori dapat diukur satu per satu:

```mermaid
flowchart LR
    FA["Fase A: Cargo Release Profile (-15 MB binary)"] --> FB["Fase B: Slint Single-Renderer & Feature Trim (-19 MB footprint)"]
    FB --> FC["Fase C: SQLite & Core Heap Hygiene (-2–4 MB heap)"]
    FC --> FD["Fase D: Close-to-Tray / Destroy Window (-40–50 MB background RAM)"]
```

---

### Fase A — Optimasi Profil Release & Ukuran Binary

#### [MODIFY] [Cargo.toml](file:///Users/jeje/project/devora/Cargo.toml)
Tambahkan blok `[profile.release]` di root workspace untuk mengoptimalkan ukuran kode (`__TEXT`), menghapus simbol debug, dan menyatukan codegen unit:

```toml
[profile.release]
opt-level = "z"
lto = "thin"
codegen-units = 1
strip = "symbols"
panic = "abort"
```

*Dampak yang diharapkan:*
- Binary `devora-desktop`: **32 MB → ~14–18 MB**.
- Menurunkan halaman `__TEXT` yang di-page-in ke RSS saat startup.
- Catatan: pastikan seluruh unit test tetap jalan normal (test memakai profil `dev`/`test`, bukan `release`).

---

### Fase B — Slint Single-Renderer & Feature Trimming

Saat ini `slint = "1.19.1"` di root `Cargo.toml` mengaktifkan seluruh default features, termasuk **kedua renderer** (`renderer-femtovg` + `renderer-software`), sehingga binary memuat `femtovg`, `glutin`, `glutin-winit`, `glow`, `cgl`, dan `OpenGL.framework` sekaligus `softbuffer`.

#### [MODIFY] [Cargo.toml](file:///Users/jeje/project/devora/Cargo.toml)
Ubah deklarasi workspace dependency `slint` agar eksplisit hanya mengaktifkan fitur yang benar-benar dibutuhkan Devora:

```toml
slint = { version = "1.19.1", default-features = false, features = [
    "compat-1-2",
    "std",
    "backend-winit",
    "renderer-software",
    "accessibility",
] }
```

*(Jika hasil uji visual/scroll menunjukkan `renderer-software` terlalu berat di layar 4K/5K, opsi fallback adalah mengganti `"renderer-software"` kembali ke `"renderer-femtovg"` — tetap hanya **1 renderer**, bukan 2.)*

#### [MODIFY] [Cargo.toml](file:///Users/jeje/project/devora/crates/ui/Cargo.toml) & [Cargo.toml](file:///Users/jeje/project/devora/apps/desktop/Cargo.toml)
Pastikan kedua crate mewarisi `slint = { workspace = true }` tanpa mengaktifkan ulang default features.

#### [MODIFY] [Cargo.toml](file:///Users/jeje/project/devora/Cargo.toml) (Audit Fitur `tokio`)
`apps/desktop/src/main.rs:48` menggunakan `Builder::new_current_thread()`, bukan multi-thread runtime!
- Ubah fitur `tokio` di root `Cargo.toml` dari `"rt-multi-thread"` menjadi `"rt"` saja (tetap menyimpan `"macros"`, `"process"`, `"time"`, `"sync"`, `"fs"`, `"io-util"`), kecuali jika ada integration test `#[tokio::test]` yang membutuhkan `rt-multi-thread` (dapat diletakkan khusus di `[dev-dependencies]` jika perlu).

*Dampak yang diharapkan:*
- Menghapus `OpenGL.framework`, `glutin`, `glow`, `femtovg`, `cgl` dari binary & runtime.
- Menghemat **~19 MB** physical footprint (menghilangkan `IOSurface`/OpenGL-over-Metal driver overhead) dan **~4–6 MB** ukuran binary.

---

### Fase C — SQLite & Core Heap Hygiene

#### [MODIFY] [lib.rs](file:///Users/jeje/project/devora/crates/database/src/lib.rs)
Perketat pragma memori SQLite di `Database::configure()` karena database lokal Devora berukuran puluhan KB (bukan GB):

```rust
fn configure(conn: &Connection) -> Result<(), DatabaseError> {
    conn.execute_batch(
        "PRAGMA foreign_keys = ON;
         PRAGMA journal_mode = WAL;
         PRAGMA cache_size = -512;
         PRAGMA mmap_size = 0;
         PRAGMA temp_store = FILE;",
    )?;
    Ok(())
}
```

#### [MODIFY] [main.rs](file:///Users/jeje/project/devora/apps/desktop/src/main.rs)
1. **Perlambat interval tick saat tidak ada proses aktif / download berjalan:**
   - Saat ini `ticker = tokio::time::interval(Duration::from_millis(250))` terus aktif 4× per detik meskipun tidak ada service berjalan atau download aktif.
   - Ubah menjadi adaptif: `250ms` saat ada download/proses aktif, atau `1500ms` saat idle penuh (menjaga CPU idle tetap `0.0%` dan mengurangi alokasi periodik).
2. **Jangan tahan `AppState` duplikat di memori setelah di-apply ke UI:**
   - Pastikan `initial_state` langsung di-drop sebelum memasuki event loop (`drop(initial_state);`).
3. **Verifikasi `assets/logo.png`:**
   - Ukuran `256×256` RGBA hanya `256 KB` di memori — sudah optimal. Tidak perlu diperbesar lagi.

---

### Fase D — Mode Menu Bar / Close-to-Tray (Target ~10–18 MB Background)

Ini adalah langkah kunci agar Devora benar-benar ringan saat developer menutup jendela UI sementara PostgreSQL/Mailpit/Nginx/Redis tetap berjalan.

#### [MODIFY] [Cargo.toml](file:///Users/jeje/project/devora/Cargo.toml) & [Cargo.toml](file:///Users/jeje/project/devora/apps/desktop/Cargo.toml)
Tambahkan `tray-icon` (lisensi `MIT OR Apache-2.0`, kompatibel dengan `deny.toml`).

#### [MODIFY] [main.rs](file:///Users/jeje/project/devora/apps/desktop/src/main.rs)
Ubah arsitektur lifecycle window di `apps/desktop/src/main.rs`:
1. Buat `TrayIcon` menggunakan ikon dari `assets/logo.png` (di-resize ke `32×32` RGBA) dengan menu:
   - **Open Devora** — membuat ulang `MainWindow` (jika belum ada), menerapkan snapshot terbaru dari `AppCore`, lalu `ui.show()`.
   - **Services Running: X / Y** (label status non-klik yang diperbarui saat state berubah).
   - **Quit Devora** — memanggil `slint::quit_event_loop()` dan keluar bersih.
2. Gunakan `slint::run_event_loop_until_quit()` (bukan `slint::run_event_loop()`):
   - Saat pengguna menekan tombol tutup (✕) pada `MainWindow`, callback `window().on_close_requested(...)` mengizinkan window ditutup (`CloseRequestResponse::HideWindow`) lalu men-**drop** instance `MainWindow` dari `Rc<RefCell<Option<MainWindow>>>` sehingga seluruh framebuffer & `IOSurface` dilepaskan oleh OS!
   - Thread `devora-core` tetap hidup memantau proses service & siap merespons begitu pengguna mengklik **Open Devora** di Menu Bar.
3. Berikan preferensi `close_to_tray` di `SettingsView` (default aktif di macOS/Windows/Linux saat tray tersedia, atau dapat dimatikan jika pengguna ingin tombol ✕ langsung keluar penuh).

---

## Verification Plan

### Automated Tests
1. Pastikan seluruh workspace tetap bersih dan seluruh test lulus:
   ```bash
   cargo fmt --all -- --check
   cargo clippy --workspace --all-targets -- -D warnings
   cargo test --workspace
   ```
2. Verifikasi lisensi dependensi (jika menambah `tray-icon`):
   - Pastikan lisensi `tray-icon` dan dependensi transitifnya sesuai allowlist di [deny.toml](file:///Users/jeje/project/devora/deny.toml).

### Memory & Performance Benchmarks (Wajib Diukur di Luar Sandbox)
Jalankan build release dan ukur **sebelum vs sesudah** setiap fase pada macOS Apple Silicon:

1. **Ukuran binary:**
   ```bash
   cargo build --release -p devora-desktop
   ls -lh target/release/devora-desktop
   size target/release/devora-desktop
   otool -L target/release/devora-desktop
   ```
2. **Physical Footprint & RSS (Jendela Terbuka — Idle 10 detik & 5 menit):**
   ```bash
   ./target/release/devora-desktop &
   PID=$!
   sleep 10
   footprint $PID
   ps -o pid,rss,vsz,%cpu,comm -p $PID
   ```
3. **Physical Footprint & RSS (Mode Background / Close-to-Tray setelah tombol ✕ ditekan):**
   - Tutup jendela utama (ikon tetap di Menu Bar), tunggu 10 detik, lalu jalankan ulang `footprint $PID` dan `ps -o rss= -p $PID` untuk memastikan memori framebuffer (~30–50 MB) benar-benar dilepas.
4. **Cold Startup Time:**
   - Catat `UI shown elapsed_ms` dari log `devora-desktop` (target tetap ≤ 2 detik).
5. **Dokumentasi Hasil:**
   - Catat tabel perbandingan lengkap Before vs After (Fase A, B, C, D) di `docs/benchmarks/memory-optimization-results.md`.
