# Rencana Perbaikan UI Devora

Dokumen ini adalah rencana implementasi teknis untuk memperbaiki seluruh temuan pada laporan audit UI [ui-review.md](../report/ui-review.md) (10 `HIGH`, 9 `MEDIUM`, 1 `LOW`).

Rencana ini disusun berurutan dari perubahan fondasi (**token & core**) → **shell & modal** → **komponen bersama** → **per halaman** agar risiko regresi minimal dan setiap langkah mudah diverifikasi.

---

## Goal Description

Menyelesaikan masalah kritis aksesibilitas, layout/clipping, kontras warna WCAG 2.2 AA, pemisahan visual aksi destruktif, keterbacaan error/path panjang, dan inkonsistensi UI pada lapisan Slint (`crates/ui/ui/`), tanpa menambah dependensi crate baru.

**Target hasil:**
- Seluruh 10 temuan `HIGH` terselesaikan (verdict berubah dari `Block` menjadi `Approve` untuk aspek kode sumber).
- Seluruh 9 temuan `MEDIUM` dan 1 temuan `LOW` tertangani sesuai skala token yang konsisten.
- Semua fungsi dan test backend yang ada tetap hijau (`cargo test --workspace`).

---

## User Review Required

> [!IMPORTANT]
> **Perubahan kecil di `devora-core` & `apps/desktop`:**
> Untuk menyediakan tombol **Copy** pada path/URI panjang dan pesan error yang dapat di-copy (temuan `HIGH` truncated content), rencana ini menambahkan satu command generik `AppCommand::CopyText { label: String, text: String }` yang langsung menggunakan helper existing `devora_platform::copy_to_clipboard`. Tidak ada crate baru yang ditambahkan.

> [!IMPORTANT]
> **Keputusan Ikon Sidebar:**
> Mengganti karakter Unicode (`▦`, `⚙`, `⬢`, `▣`, `⇄`, `☰`) dengan ikon vektor SVG monokrom akan disimpan di `assets/icons/` (mengikuti struktur repo yang sudah dirancang di `docs/plan/README.md`). Pastikan ikon SVG bergaya outline seragam (stroke `1.5px`, `20x20` atau `24x24` viewBox) dan diwarnai via `colorize` di Slint.

---

## Open Questions

> [!NOTE]
> Jika tidak ada preferensi lain, rencana ini menggunakan opsi default di bawah:
> 1. **Aksi sekunder di `ServicesView`:** apakah cukup dibagi menjadi **2 baris terstruktur** (baris 1: aksi lifecycle utama + `Logs`; baris 2: `Edit Ports`, `Open Web UI`, `Reload`, dan `Remove` terpisah di sisi kanan), atau ingin memakai dropdown/menu overflow? *(Default rencana: **2 baris terstruktur**, lebih sederhana di Slint tanpa membangun custom popup menu baru.)*
> 2. **Dark mode toggle di `SettingsView`:** `Theme.dark-mode` sudah tersedia di `theme.slint` tetapi belum ada UI toggle. Apakah ingin sekalian diaktifkan di plan ini? *(Default rencana: **di luar cakupan** agar perubahan fokus pada perbaikan audit; token dark mode tetap diperbaiki kontrasnya.)*

---

## Proposed Changes

Urutan pengerjaan dibagi menjadi 5 gelombang (dependencies first):

```mermaid
flowchart LR
    W1["Gelombang 1: Theme & Core (CopyText)"] --> W2["Gelombang 2: Shared Components (StatusBadge, DangerButton, Sidebar)"]
    W2 --> W3["Gelombang 3: MainWindow (Modal Root + Non-Overlay Banners)"]
    W3 --> W4["Gelombang 4: Responsive Dialogs"]
    W4 --> W5["Gelombang 5: Views (Dashboard, Services, Runtimes, Ports, Settings)"]
```

---

### Gelombang 1 — Theme Tokens & Core `CopyText`

#### [MODIFY] [theme.slint](file:///Users/jeje/project/devora/crates/ui/ui/theme.slint)
Perbaiki pasangan warna yang gagal WCAG 1.4.3 AA, tambahkan token semantik yang hilang (`accent-on`, `backdrop`, `danger-hover`, `focus-ring`), dan tambahkan skala tipografi terpusat (minimal `12px`).

```slint
export global Theme {
    in-out property <bool> dark-mode: false;

    out property <color> bg: dark-mode ? #0f1317 : #f4f6f8;
    out property <color> surface: dark-mode ? #171c22 : #ffffff;
    out property <color> surface-muted: dark-mode ? #1f262e : #eef1f5;
    out property <color> border: dark-mode ? #2b343d : #dce1e7;
    out property <color> text: dark-mode ? #e7ecf1 : #1a2128;
    out property <color> text-muted: dark-mode ? #98a5b1 : #5e6a76;

    // Adjusted for >= 4.5:1 contrast on accent-soft (light: #1d4ed8 on #dbeafe = 5.47:1)
    out property <color> accent: dark-mode ? #60a5fa : #1d4ed8;
    out property <color> accent-on: dark-mode ? #0f172a : #ffffff; // dark: 7.45:1, light: 6.70:1
    out property <color> accent-soft: dark-mode ? #1e3a5f : #dbeafe;
    out property <color> focus-ring: dark-mode ? #93c5fd : #1d4ed8;

    // Adjusted for >= 4.5:1 contrast on surface-muted (light: #166534 on #eef1f5 = 6.23:1)
    out property <color> success: dark-mode ? #4ade80 : #166534;
    out property <color> success-soft: dark-mode ? #14351f : #dcfce7;

    out property <color> warning: dark-mode ? #fbbf24 : #92400e;
    out property <color> warning-soft: dark-mode ? #3a2c0a : #fef3c7;

    out property <color> danger: dark-mode ? #f87171 : #b91c1c;
    out property <color> danger-on: dark-mode ? #0f172a : #ffffff;
    out property <color> danger-soft: dark-mode ? #3b1515 : #fee2e2;

    out property <color> neutral-soft: dark-mode ? #262f38 : #e8ecf0;
    out property <color> backdrop: #00000066;

    // Typography scale (floor 12px)
    out property <length> font-xs: 12px;
    out property <length> font-sm: 13px;
    out property <length> font-base: 14px;
    out property <length> font-md: 15px;
    out property <length> font-lg: 16px;
    out property <length> font-xl: 18px;
    out property <length> font-page: 24px;

    out property <length> radius: 8px;
    out property <length> radius-sm: 6px;
    out property <length> radius-pill: 12px;
    out property <length> spacing: 12px;
    out property <length> page-padding: 24px;
    out property <length> sidebar-width: 220px;
}
```

> Catatan: setelah mengubah nilai hex di `theme.slint`, seluruh pasangan warna wajib dihitung ulang dengan skrip kontras Python pada tahap verifikasi.

#### [MODIFY] [command.rs](file:///Users/jeje/project/devora/crates/core/src/command.rs)
Tambahkan varian:
```rust
CopyText {
    label: String,
    text: String,
},
```
beserta mapping `"copy_text"` di `AppCommand::name()`.

#### [MODIFY] [app.rs](file:///Users/jeje/project/devora/crates/core/src/app.rs)
Tambahkan handler `AppCommand::CopyText { label, text }` yang memanggil `devora_platform::copy_to_clipboard(&text)` dan mengembalikan `AppEvent::NoticeOccurred { message: format!("{label} copied to clipboard") }` (atau `ErrorOccurred` bila gagal).

#### [MODIFY] [main.rs](file:///Users/jeje/project/devora/apps/desktop/src/main.rs)
Daftarkan callback `ui.on_copy_text(move |label, text| ...)` yang mengirim `AppCommand::CopyText`.

---

### Gelombang 2 — Komponen Bersama & Ikon Vektor

#### [NEW] `assets/icons/*.svg`
Tambahkan 6 ikon SVG monokrom sederhana (`stroke="currentColor"`, `stroke-width="1.5"`, `fill="none"`, `viewBox="0 0 24 24"`):
- `dashboard.svg`
- `services.svg`
- `runtimes.svg`
- `projects.svg`
- `ports.svg`
- `settings.svg`

#### [NEW] [controls.slint](file:///Users/jeje/project/devora/crates/ui/ui/components/controls.slint)
Komponen reusable ringan tanpa dependensi baru:
- **`DangerButton`**: tombol dengan background `Theme.danger-soft` (atau border `Theme.danger`), teks `Theme.danger` (hover/pressed state + focus ring via `FocusScope`, `accessible-role: button`, handler `Key.Return`/`Key.Space`, state `enabled: false` yang jelas).
- **`TabButton`**: tombol tab dengan indikator aktif bawah (garis aksen `2px` + teks `Theme.accent` tebal + `accessible-role: tab` + `FocusScope`).
- **`CopyablePathRow`**: baris metadata teknis (`label`, `value`, `wrap` / `elide` + tombol `Copy` kecil) yang bisa dipakai ulang di `ServicesView`, `RuntimesView`, `PortsView`, dan `SettingsView`.

#### [MODIFY] [status_badge.slint](file:///Users/jeje/project/devora/crates/ui/ui/components/status_badge.slint)
- Pindahkan helper `pure function status-kind(status: string) -> StatusKind` (yang sebelumnya duplikat di `dashboard.slint` dan `services.slint`) ke global `StatusHelpers` di file ini.
- Tambahkan varian/komponen `InlineStatusBadge` (`valid`, `invalid`, `unknown`, `available`, `conflict`, `in-use`) agar `RuntimesView` dan `PortsView` selalu menampilkan **ikon + teks**, konsisten dengan `StatusBadge`.
- Gunakan `Theme.font-xs` (`12px`) dan `Theme.radius-pill`.

#### [MODIFY] [sidebar.slint](file:///Users/jeje/project/devora/crates/ui/ui/components/sidebar.slint)
- Bungkus `SidebarItem` dengan `FocusScope`:
  - `accessible-role: button;`
  - `accessible-label: root.label;`
  - `key-pressed(event)` menangani `Key.Return` & `Key.Space`
  - Visual fokus: `border-width: fs.has-focus ? 2px : 0px; border-color: Theme.focus-ring;`
  - Visual hover/pressed memakai `TouchArea` bernama `ta`:
    `background: root.active ? Theme.accent-soft : (ta.pressed ? Theme.neutral-soft : (ta.has-hover ? Theme.surface-muted : transparent));`
- Ganti `Text` Unicode glyph dengan `Image { source: root.icon; colorize: ...; width: 18px; height: 18px; }`.
- Ganti hardcoded `#ffffff` pada logo `"D"` dengan `Theme.accent-on`.
- Naikkan footer text dari `11px` ke `Theme.font-xs` (`12px`).

---

### Gelombang 3 — `MainWindow`: Modal Root & Non-Overlay Banners

#### [MODIFY] [main_window.slint](file:///Users/jeje/project/devora/crates/ui/ui/main_window.slint)
1. **Tambahkan callback** `callback copy-text(string, string);` dan teruskan ke view/banner.
2. **Ubah banner Notice & Error dari floating overlay menjadi bagian `VerticalLayout` area konten:**
   - Hapus `x: 24px; y: parent.height - 116px;` dan `height: 44px;`.
   - Letakkan banner di bawah konten aktif di dalam `VerticalLayout` agar saat muncul, `ScrollView` menyusut dengan rapi (tidak pernah menutupi tombol bawah — **memperbaiki WCAG 2.4.11**).
   - Hilangkan celah kosong `64px` saat hanya notice yang tampil.
   - Ganti `overflow: elide` menjadi `wrap: word-wrap` + `min-height: 44px`, dan tambahkan tombol **`Copy`** di banner error agar pesan konflik port/PID panjang dapat disalin utuh.
3. **Pindahkan seluruh 6 overlay modal ke level root `Window` (di luar `HorizontalLayout` Sidebar):**
   - Modal menutupi penuh jendela termasuk sidebar (`width: 100%; height: 100%; background: Theme.backdrop;`).
   - Tambahkan `TouchArea {}` sebagai child pertama di backdrop untuk menahan klik agar tidak tembus ke sidebar/halaman di belakang.
   - Bungkus konten modal dengan `FocusScope` yang menangani `Key.Escape` untuk menutup dialog (kecuali saat `installing == true` pada dialog Add Service/Runtime).
   - Gunakan ukuran dialog responsif berbasis `parent.width` / `parent.height` (menggantikan posisi absolut yang memotong dialog).
   - Tambahkan prop ringkasan status dashboard (`services-failed`, `services-conflicts` atau dihitung dari `services` model di Slint).

---

### Gelombang 4 — Responsive Dialogs (`dialogs.slint`)

#### [MODIFY] [dialogs.slint](file:///Users/jeje/project/devora/crates/ui/ui/components/dialogs.slint)
1. **Ukuran adaptif untuk semua 6 dialog** (tidak ada lagi yang melampaui `parent.width - 48px` atau `parent.height - 48px`):
   - `AddServiceDialog`: `max-w: 720px`, `max-h: 520px` (dihitung lewat `Math.min(720px, root.host-width - 48px)` atau diteruskan `in property <length> available-width` / `available-height` dari overlay).
   - `LogViewerPanel`: `Math.min(860px, available-width - 48px)` × `Math.min(600px, available-height - 48px)`.
   - `AddRuntimeDialog`: `Math.min(760px, available-width - 48px)` × `Math.min(540px, available-height - 48px)`.
   - `EditPortsDialog`: `min-height` adaptif dengan lebar `Math.min(460px, available-width - 48px)`.
   - `ConfirmRemoveDialog` & `ConfirmRemoveRuntimeDialog`: `Math.min(540px, available-width - 48px)` dengan tinggi mengikuti konten (`wrap: word-wrap` pada path, tidak terpotong!).
2. **Ganti tab button biasa** di `AddServiceDialog` & `AddRuntimeDialog` dengan `TabButton` dari `controls.slint` agar tab aktif terlihat jelas.
3. **Pastikan `vertical-stretch: 1`** pada `VerticalLayout` pembungkus tab di `AddServiceDialog` dan `AddRuntimeDialog` agar `ScrollView` mengisi penuh tinggi dialog dengan benar.
4. **Ganti tombol konfirmasi penghapusan** (`Remove Service`, `Remove Runtime`) dengan `DangerButton`.
5. **Perbaiki copy `ConfirmRemoveDialog`:** tambahkan properti `in property <string> service-type` agar teks checkbox tidak lagi meng-hardcode `(pgdata / mailpit.db)` untuk Nginx/MySQL/MariaDB. Gunakan copy kontekstual (mis. `"Also delete this instance's data directory"` + path penuh dengan `wrap: word-wrap`).
6. **Naikkan seluruh teks `11px`** di dialog menjadi `Theme.font-xs` (`12px`).
7. **Path panjang** di hasil deteksi (`binary-path`, `executable-path`, `log-dir`, `data-dir`, `install-dir`) diberi `Copy` button atau `wrap: word-wrap` sehingga tidak ada path terpotong tanpa akses ke nilai lengkap.

---

### Gelombang 5 — Views (`dashboard`, `services`, `runtimes`, `ports`, `settings`)

#### [MODIFY] [dashboard.slint](file:///Users/jeje/project/devora/crates/ui/ui/views/dashboard.slint)
- Bungkus konten utama dengan `ScrollView` agar tidak terpotong pada `min-height: 640px`.
- Ganti hardcoded `StatusBadge { kind: StatusKind.running; }` + `"Environment ready"` menjadi status **aktual** yang dihitung dari daftar `services`:
  - Jika ada service dengan `status == "failed"` → `StatusKind.failed` + judul `"Attention needed"` + ringkasan jumlah service gagal.
  - Else jika ada service dengan `conflict-summary != ""` → `StatusKind.starting` (warning amber) + `"Port conflict detected"` + panduan buka halaman Ports/Services.
  - Else → `StatusKind.running` + `"Environment ready"`.
- Perbarui empty state agar mencantumkan semua service didukung (Mailpit, PostgreSQL, Nginx, MySQL, atau MariaDB).
- Pakai `StatusHelpers.status-kind()` (hapus duplikasi lokal).

#### [MODIFY] [services.slint](file:///Users/jeje/project/devora/crates/ui/ui/views/services.slint)
- Tambahkan `wrap: word-wrap;` pada subjudul header (`services.slint:61-65`).
- Saat `services.length == 0`, tampilkan tombol `"Add / Detect Service"` **satu kali** (di empty state saja atau di header saja) untuk menghindari duplikasi CTA.
- Gunakan `CopyablePathRow` untuk `Binary`, `Data`, `Config`, dan `Connection URI` (serta `Web UI`) agar path/URI panjang selalu bisa disalin utuh.
- Rapikan baris tombol aksi menjadi **2 baris terstruktur** agar tidak overflow di `740px`:
  - Baris 1 (lifecycle & observability): `Start` / `Stop` / `Restart` / `Reload` / `Logs`
  - Baris 2 (konfigurasi & aksi berisiko, dengan `horizontal-stretch: 1` spacer): `Edit Ports`, `Open Web UI`, lalu di kanan: `Force Stop` (`DangerButton`) dan `Remove` (`DangerButton`).
- Gunakan `StatusHelpers.status-kind()` dan skala `Theme.font-*` (`>= 12px`).

#### [MODIFY] [runtimes.slint](file:///Users/jeje/project/devora/crates/ui/ui/views/runtimes.slint)
- Hindari duplikasi tombol `"Add / Detect Runtime"` saat `runtimes.length == 0`.
- Ganti teks status validasi polos (`Valid` / `Invalid` / `Unknown`) dengan `InlineStatusBadge` (ikon + teks).
- Gunakan `CopyablePathRow` untuk `Executable` dan `Install dir` (dan tombol Copy di daftar detected runtimes).
- Ganti tombol `Remove` menjadi `DangerButton`.
- Naikkan seluruh teks `11px` ke `Theme.font-xs` (`12px`).

#### [MODIFY] [ports.slint](file:///Users/jeje/project/devora/crates/ui/ui/views/ports.slint)
- Tambahkan `wrap: word-wrap;` pada subjudul header (`ports.slint:32-36`).
- Tambahkan label terlihat `"Port number"` untuk `LineEdit` pengecekan port kustom + `accessible-label: "Port number";`.
- Ganti teks status `Available`/`Conflict` dan hasil custom port check menjadi `InlineStatusBadge` (ikon + teks).
- Gunakan `CopyablePathRow` atau `wrap: word-wrap` untuk `Owner:` agar informasi proses panjang tidak terpotong permanen.
- Naikkan seluruh teks `11px` ke `Theme.font-xs` (`12px`).

#### [MODIFY] [settings.slint](file:///Users/jeje/project/devora/crates/ui/ui/views/settings.slint)
- Bungkus konten utama dengan `ScrollView`.
- Ubah `PathRow` dari `height: 42px` tetap menjadi `min-height: 42px` dengan tombol `Copy` selain `Open ... Folder` (path tidak lagi terpotong permanen).
- Ubah container `AboutSlint` dari `width: 300px` kaku menjadi adaptif (`max-width: 300px; min-width: 220px;`).
- Gunakan skala `Theme.font-*`.

---

## Verification Plan

### Automated Tests
1. Format & lint seluruh workspace:
   ```bash
   cargo fmt --all -- --check
   cargo clippy --workspace --all-targets -- -D warnings
   ```
2. Build & unit/integration test:
   ```bash
   cargo test --workspace
   ```
3. Validasi ulang kontras WCAG 2.2 dengan skrip Python terhadap seluruh pasangan warna final di `theme.slint` (mode terang **dan** gelap): target **seluruh pasangan teks ≥ 4.5:1**.
4. Cek pencarian statis untuk memastikan tidak ada lagi:
   - `font-size: 11px` di `crates/ui/ui/`
   - hardcoded hex `#ffffff` / `#00000055` di luar `theme.slint`
   - duplikasi `pure function status-kind(` di `views/`

### Manual Verification
1. Jalankan aplikasi desktop (`cargo run -p devora-desktop`) pada ukuran jendela **minimum (`960×640`)**:
   - Buka **LogViewerPanel**, **AddServiceDialog**, **AddRuntimeDialog**, **EditPortsDialog**, dan **ConfirmRemoveDialog**: pastikan seluruh modal menutupi sidebar, tidak ada konten/tombol `Close` yang terpotong, klik backdrop tidak tembus ke sidebar, dan tombol `Escape` menutup modal.
   - Navigasi seluruh menu sidebar hanya menggunakan keyboard (`Tab` → `Enter`/`Space`), pastikan fokus selalu terlihat jelas.
   - Trigger notice & error panjang (mis. konflik port): pastikan banner tidak menutupi tombol bawah, teks membungkus penuh, dan tombol `Copy` bekerja.
   - Cek halaman **Dashboard**, **Services**, **Runtimes**, **Ports**, dan **Settings**: verifikasi subjudul membungkus rapi, `DangerButton` tampil jelas pada `Force Stop` & `Remove`, tab aktif di dialog Add terlihat jelas, status Dashboard mencerminkan kondisi aktual, dan path panjang dapat disalin utuh.
2. Perbarui [ui-review.md](../report/ui-review.md) atau buat `walkthrough.md` dengan hasil verifikasi akhir (termasuk screenshot bila dijalankan di sesi GUI).
