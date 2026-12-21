mod mailpit;
mod mysql;
mod nginx;
mod postgresql;

pub use mailpit::MailpitAdapter;
pub use mysql::{MariadbAdapter, MysqlAdapter};
pub use nginx::NginxAdapter;
pub use postgresql::PostgresqlAdapter;
