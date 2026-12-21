# Laporan Re-Audit UI Devora (`better-interface` — Putaran 2)

**Tanggal:** 21 Desember 2026  
**Baseline sebelumnya:** [ui-review.md](./ui-review.md) (`Block` — 10 `HIGH`, 9 `MEDIUM`, 1 `LOW`)  
**Status kode:** Working tree setelah implementasi [ui-polish-and-fixes.md](../plan/ui-polish-and-fixes.md)  
**Metode:** Re-audit lintas disiplin `better-interface` (`better-accessibility`, `better-layout`, `better-writing`, `better-typography`, `better-colors`, `better-ui`, `better-motion`).

---

## Scope and Coverage

- **Cakupan:** Seluruh file Slint di `crates/ui/ui/` (13 file termasuk `components/controls.slint`), `assets/icons/*.svg`, dan wiring UI di [main.rs](file:///Users/jeje/project/devora/apps/desktop/src/main.rs).
- **Perbandingan terhadap Putaran 1:** **9 dari 10 temuan `HIGH`** dan **8 dari 9 temuan `MEDIUM`** sudah terselesaikan penuh. Ditemukan **1 sisa `HIGH`** (perilaku `FocusScope` pada `ModalOverlay`), **3 `MEDIUM`**, dan **3 `LOW`**.
- **Batas review:** Audit kode sumber + audit statis + verifikasi rasio kontras WCAG 2.2 otomatis + `cargo check`/`clippy`/`test`. Inspeksi visual runtime (screenshot/eksekusi GUI), pengujian screen reader AccessKit nyata, dan rendering Windows/Linux berstatus **Not verified**.

| Domain | Evidence inspected | Result |
| --- | --- | --- |
| Accessibility | `main_window.slint` (`ModalOverlay`), `controls.slint`, `sidebar.slint`, `dialogs.slint`, `ports.slint`, `services.slint`, `runtimes.slint` | 2 findings (1 `HIGH`, 1 `MEDIUM`) |
| Layout | `dialogs.slint`, `main_window.slint`, `dashboard.slint`, `services.slint`, `settings.slint` | 1 finding (`LOW`) |
| Writing | `dashboard.slint`, `dialogs.slint`, `services.slint`, `runtimes.slint`, `ports.slint` | 1 finding (`MEDIUM`) |
| Typography | Audit `font-size:` dan `wrap:` di seluruh `crates/ui/ui/` | 1 finding (`LOW`) |
| Colors | Seluruh 31 pasangan token light/dark di `theme.slint` (kalkulasi rasio WCAG 2.2) | Clear (0 pasangan gagal ≥ 4.5:1) |
| UI polish | `sidebar.slint`, `controls.slint`, `status_badge.slint`, `dialogs.slint` | 2 findings (1 `MEDIUM`, 1 `LOW`) |
| Motion | Audit properti animasi/transition di `crates/ui/ui/` | Clear |

---

## Ringkasan Penyelesaian dari Putaran 1

| Temuan Putaran 1 | Status |
| --- | --- |
| Clipping `LogViewerPanel`/`AddRuntimeDialog` di `960×640` (`HIGH`) | Selesai (`Math.min(..., available - 48px)` di root `Window`) |
| `SidebarItem` tanpa keyboard/focus/nama aksesibel (`HIGH`) | Selesai (`FocusScope`, `accessible-role`, `accessible-label`, `Enter`/`Space`, focus ring) |
| Modal backdrop click leak & `Escape` (`HIGH`) | **Sebagian** (`TouchArea` & cover sidebar selesai; `FocusScope` trap & `init` focus masih perlu diperbaiki — lihat temuan #1 di bawah) |
| Banner overlay menutupi kontrol bawah & `elide` error (`HIGH`) | Selesai (layout non-overlay, `wrap: word-wrap`, tombol `Copy` error) |
| Aksi destruktif tanpa pembeda visual (`HIGH`) | Selesai (`DangerButton` dipakai konsisten) |
| Kontras light `accent`/`accent-soft` 4.24:1 (`HIGH`) | Selesai (**5.49:1**) |
| Kontras light `success`/`surface-muted` 4.43:1 (`HIGH`) | Selesai (**6.29:1**) |
| Path terpotong tanpa akses nilai penuh (`HIGH`) | Selesai (`CopyablePathRow` + `wrap: word-wrap` di logs/confirm dialog) |
| Subjudul `ServicesView`/`PortsView` tanpa `wrap` (`HIGH`) | Selesai |
| Dashboard hardcoded `"Environment ready"` (`HIGH`) | Selesai (dihitung dari `services-failed` & `services-conflicts`) |
| Tab aktif tidak terlihat di Add dialog (`MEDIUM`) | Selesai (`TabButton`) |
| Baris aksi `ServicesView` terlalu padat (`MEDIUM`) | Selesai (2 baris terstruktur) |
| `DashboardView`/`SettingsView` tanpa `ScrollView` & fixed `height: 42px` (`MEDIUM`) | Selesai |
| `LineEdit` port tanpa label (`MEDIUM`) | Selesai |
| Kontras logo dark `#ffffff`/`#60a5fa` 2.54:1 (`MEDIUM`) | Selesai (`Theme.accent-on` → **7.02:1**) |
| 20+ teks `11px` & hex hardcoded (`MEDIUM`) | Selesai (0 `11px`, 0 hardcoded `#ffffff`/`#00000055`) |
| Ikon Unicode sidebar (`MEDIUM`) | Selesai (6 SVG monokrom di `assets/icons/`) |
| Copy empty state Dashboard & `ConfirmRemoveDialog` (`MEDIUM`) | Selesai |
| Duplikasi `status-kind()` & badge `Runtimes`/`Ports` (`LOW`) | Selesai (`StatusHelpers` + `InlineStatusBadge`) |

---

## Findings (Sisa & Temuan Baru)

| Severity | Domain | Location | Before | After | Why |
| --- | --- | --- | --- | --- | --- |
| HIGH | Accessibility | `crates/ui/ui/main_window.slint:27-51` | `ModalOverlay` menempatkan `fs := FocusScope` sebagai **sibling** dari `@children` (bukan membungkus `@children`), tidak memanggil fokus awal saat modal dibuka, dan tidak mengisolasi siklus `Tab` agar tidak keluar ke sidebar/halaman di belakang modal. | Bungkus `@children` di dalam `FocusScope` (agar `Key.Escape` tertangkap meski fokus sedang berada di tombol/input dalam dialog), panggil `fs.focus()` pada `init`, dan pertimbangkan menonaktifkan/me-non-focusable konten belakang saat ada modal aktif (`root.any-modal-open`). | **Escalation trigger (keyboard/focus trap):** `Key.Escape` bisa tidak terpanggil saat fokus berada di child widget (mis. `Button` atau `LineEdit`), dan tombol `Tab` masih dapat berpindah ke kontrol di belakang backdrop redup. |
| MEDIUM | Accessibility | `crates/ui/ui/components/controls.slint:142-146`<br>`crates/ui/ui/components/dialogs.slint:190-194`<br>`crates/ui/ui/components/dialogs.slint:765-769` | Setiap `CopyablePathRow` dan daftar hasil deteksi menampilkan tombol berlabel `"Copy"` tanpa `accessible-label` kontekstual yang menyebut field/item yang disalin. | Tambahkan `accessible-label: "Copy " + root.label;` pada tombol `Copy` di `CopyablePathRow` (dan `"Copy binary path for " + item.name` / `"Copy executable path for " + item.name` di dialog deteksi). | Pengguna screen reader yang menavigasi daftar tombol akan mendengar `"Copy, Copy, Copy, Copy"` tanpa konteks nilai mana yang disalin. |
| MEDIUM | Writing | `crates/ui/ui/views/dashboard.slint:131-133` | Menggunakan string fragmen `root.services-failed + " service(s) failed"` dan `root.services-conflicts + " service(s) have port conflicts"`. | Gunakan bentuk tunggal/jamak eksplisit: `root.services-failed == 1 ? "1 service failed" : root.services-failed + " services failed"` (dan sama untuk konflik port). | Menghindari bentuk kaku `service(s)` sesuai panduan `better-writing` (satu kalimat utuh + pluralisasi yang benar). |
| MEDIUM | UI polish | `crates/ui/ui/components/controls.slint:53-57`<br>`crates/ui/ui/components/controls.slint:114-118`<br>`crates/ui/ui/components/sidebar.slint:54-57` | `TouchArea` pada `DangerButton`, `TabButton`, dan `SidebarItem` memanggil `root.clicked()` tanpa memindahkan fokus ke `fs` (`fs.focus()`), dan `DangerButton` memakai `min-height: 30px` vs standar tinggi `Button` Slint. | Tambahkan `fs.focus();` sebelum `root.clicked();` (opsional pada tombol non-sidebar) dan samakan visual tinggi tombol dengan `std-widgets.slint` bila tampak tidak sejajar secara runtime. | Menjaga konsistensi fokus keyboard setelah interaksi pointer (mis. user klik tab lalu langsung tekan `Tab`). |
| LOW | Layout | `crates/ui/ui/views/dashboard.slint:32,38`<br>`crates/ui/ui/components/dialogs.slint:321` | `MetricCard` (`value`, `detail`) dan judul `LogViewerPanel` (`Logs — <service-name>`) masih memakai `overflow: elide` tanpa mekanisme melihat teks penuh jika nilainya sangat panjang. | Gunakan `wrap: word-wrap` pada `detail` di `MetricCard` (dan bila perlu pada judul panjang `LogViewerPanel`). | Mencegah teks OS/versi panjang terpotong permanen pada kartu sempit. |
| LOW | Typography | `crates/ui/ui/components/sidebar.slint:97`<br>`crates/ui/ui/views/dashboard.slint:29` | Masih tersisa 2 nilai `font-size` literal di luar token `Theme`: `17px` (nama brand `"Devora"`) dan `22px` (angka `MetricCard`). | Gunakan `Theme.font-xl` (`18px`) di sidebar dan tambahkan `font-metric: 22px` (atau gunakan `Theme.font-page`) di `theme.slint`. | Menutup konsistensi 100% skala tipografi pada token `Theme`. |
| LOW | UI polish | `crates/ui/ui/components/dialogs.slint:506` | `ConfirmRemoveDialog` menerima `in property <string> service-type: "";` tetapi properti tersebut belum digunakan di body dialog. | Gunakan `service-type` untuk memperjelas keterangan file data per tipe service (mis. PostgreSQL vs Mailpit vs MariaDB), atau hapus properti jika tidak diperlukan. | Menghindari prop mati yang tidak membawa efek visual/perilaku. |

---

## Verification

### Checks passed
- **Kontras WCAG 2.2 (seluruh 31 pasangan light & dark di `theme.slint`):** **0 gagal** (semua ≥ 4.5:1):
  - Light `accent` (`#1d4ed8`) on `accent-soft` (`#dbeafe`): **5.49:1**
  - Light `success` (`#166534`) on `surface-muted` (`#eef1f5`): **6.29:1**
  - Light `danger` (`#991b1b`) on `danger-soft` (`#fee2e2`): **6.80:1**
  - Light `danger` (`#991b1b`) on `danger-soft-hover` (`#fecaca`): **5.74:1**
  - Dark `accent-on` (`#0f172a`) on `accent` (`#60a5fa`): **7.02:1**
- **Audit statis `crates/ui/ui/`:**
  - `font-size: 11px`: **0 temuan**
  - Hardcoded `#ffffff` / `#00000055` di luar `theme.slint`: **0 temuan**
  - Duplikasi `pure function status-kind(`: **0** (hanya di `components/status_badge.slint:13`)
- **Build & lint:** `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, dan `cargo check -p devora-desktop` → **lulus tanpa error/warning**.
- **Test unit & integration:** lulus di `archive` (8), `config` (5), `core` (23), `database` (5), `domain` (8), `downloader` (6), `logging` (1), `network-manager` (3), `runtime-manager` (12), `service-manager` (18), `ui` (0).

### Not verified
- **Inspeksi visual runtime (`cargo run -p devora-desktop` di `960×640`)**: belum diverifikasi dengan screenshot/interaksi GUI langsung.
- **Pengujian AccessKit / screen reader nyata**: belum dijalankan.
- **3 test `process_start_token` (`devora-platform` & `devora-process-manager`)**: gagal hanya karena batasan macOS sandbox (`ps`).

---

## Verdict

**`Block` (tipis — tersisa 1 temuan `HIGH`)** — Sebagian besar masalah besar dari Putaran 1 (**9/10 `HIGH`** dan **8/9 `MEDIUM`**) sudah bersih. Hanya **`ModalOverlay` `FocusScope` (wrapping `@children` + fokus awal + isolasi Tab)** yang masih berstatus `HIGH`.

Setelah `ModalOverlay` diperbaiki (ditambah perbaikan kecil `accessible-label` tombol `Copy` dan pluralisasi `service(s)`), kode sumber UI siap menyandang **`Approve`** sebelum dilanjutkan ke verifikasi visual runtime & Tahap 3.
