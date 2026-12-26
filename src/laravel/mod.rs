use crate::Client;
use crate::Config;
pub(crate) mod install;
pub(crate) mod middleware;
pub(crate) mod request;
/// Run a Laravel application with automatic setup and a bounded final drain.
/// Monitoring configuration failures must not take the application down.
pub fn run(app: ::laravel::foundation::ApplicationBuilder) -> std::process::ExitCode {
    let Ok(client) = Client::new(Config::from_env()) else {
        eprintln!("LaraOwl disabled: check the ingestion configuration");
        return app.run();
    };
    let exit = client.install(app).run();
    if let Err(reason) = client.flush_blocking(std::time::Duration::from_secs(6)) {
        eprintln!("{reason}");
    }
    exit
}
