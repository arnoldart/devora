use std::rc::Rc;

use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Platform, PlatformError, WindowAdapter};
use slint::{PhysicalSize, Rgb8Pixel};

use super::*;

struct TestPlatform(Rc<MinimalSoftwareWindow>);

impl Platform for TestPlatform {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        Ok(self.0.clone())
    }
}

fn service(key: &str, name: &str, id: &str) -> UnifiedServiceRow {
    UnifiedServiceRow {
        group_key: key.into(),
        display_name: name.into(),
        kind: "daemon".into(),
        active_id: id.into(),
        active_version: "16.4".into(),
        meta_subtitle: "Database · Port 5432".into(),
        status_label: "Stopped".into(),
        status_tone: "neutral".into(),
        can_start: true,
        can_edit_ports: true,
        connection_uri: "postgres://localhost:5432".into(),
        versions: slint::ModelRc::new(slint::VecModel::from(vec![UnifiedVersionRow {
            id: id.into(),
            kind: "daemon".into(),
            version: "16.4".into(),
            source: "managed".into(),
            binary_path: "/opt/devora/postgresql/bin/postgres".into(),
            is_active: true,
            can_edit_ports: true,
            can_remove: true,
            ..Default::default()
        }])),
        ..Default::default()
    }
}

#[test]
fn desktop_redesign_renders_and_retains_service_selection() {
    let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    slint::platform::set_platform(Box::new(TestPlatform(window.clone()))).unwrap();
    let ui = MainWindow::new().unwrap();

    let pg = service("postgres", "PostgreSQL", "pg-16");
    let redis = service("redis", "Redis", "redis-7");
    set_visible_services(&ui, vec![pg.clone(), redis.clone()]);
    assert_eq!(ui.get_selected_service_key(), "postgres");
    ui.set_selected_service_key("redis".into());
    let next_redis = service("redis", "Redis", "redis-8");
    set_visible_services(&ui, vec![next_redis.clone(), pg.clone()]);
    assert_eq!(ui.get_selected_service_key(), "redis");
    assert_eq!(
        ui.get_unified_services().row_data(0).unwrap().active_id,
        "redis-8"
    );
    set_visible_services(&ui, vec![pg.clone()]);
    assert_eq!(ui.get_selected_service_key(), "postgres");
    set_visible_services(&ui, vec![]);
    assert!(ui.get_selected_service_key().is_empty());

    set_visible_services(&ui, vec![pg, next_redis]);
    ui.set_unified_total_count(2);
    ui.set_unified_daemon_count(2);
    let postgres = ServiceRow {
        id: "pg-16".into(),
        name: "PostgreSQL".into(),
        status: "stopped".into(),
        ports_summary: "5432".into(),
        can_start: true,
        can_edit_ports: true,
        port1_port: 5432,
        port1_label: "Database".into(),
        ..Default::default()
    };
    ui.set_services_total(1);
    ui.set_services(slint::ModelRc::new(slint::VecModel::from(vec![
        postgres.clone()
    ])));
    ui.set_port_rows(slint::ModelRc::new(slint::VecModel::from(vec![PortRow {
        label: "Database".into(),
        host: "127.0.0.1".into(),
        port: 5432,
        service_name: postgres.name.clone(),
        status: "Conflict".into(),
        owner: "another process".into(),
        service: postgres,
        ..Default::default()
    }])));
    ui.set_os_name("macOS".into());
    ui.set_arch("arm64".into());
    ui.set_projects(slint::ModelRc::new(slint::VecModel::from(vec![
        ProjectRow {
            id: "demo".into(),
            name: "Storefront".into(),
            path: "/tmp/projects/storefront".into(),
            ..Default::default()
        },
    ])));
    apply_project_search(&ui);
    assert_eq!(ui.get_filtered_projects().row_count(), 1);
    ui.set_project_query("missing".into());
    apply_project_search(&ui);
    assert_eq!(ui.get_filtered_projects().row_count(), 0);
    ui.set_project_query("STOREFRONT".into());
    apply_project_search(&ui);
    assert_eq!(ui.get_filtered_projects().row_count(), 1);

    ui.show().unwrap();
    for (width, height) in [(1360, 880), (960, 640)] {
        window.set_size(PhysicalSize::new(width, height));
        for dark in [false, true] {
            ui.set_dark_appearance(dark);
            for page in 0..5 {
                ui.set_current_page(page);
                let mut pixels = vec![Rgb8Pixel::default(); (width * height) as usize];
                assert!(window.draw_if_needed(|renderer| {
                    renderer.render(&mut pixels, width as usize);
                }));
                assert!(pixels.iter().any(|pixel| *pixel != pixels[0]));
                if let Ok(dir) = std::env::var("DEVORA_TEST_PREVIEW_DIR") {
                    let mut data = format!("P6\n{width} {height}\n255\n").into_bytes();
                    for color in &pixels {
                        data.extend([color.r, color.g, color.b]);
                    }
                    std::fs::write(format!("{dir}/{page}-{width}-{dark}.ppm"), data).unwrap();
                }
            }
        }
    }
}
