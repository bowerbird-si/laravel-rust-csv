use laravel::config::{Config, Env};
use laravel::container::{Container, Registrar};
use laravel::foundation::ServiceProvider;

use crate::{ConfigError, CsvConfig, CsvDownload, CsvStreamBuilder, CsvUpload, Result};

/// Factory for CSV uploads and league/csv-style downloads using validated app settings.
///
/// ```
/// use laravel_rust_csv::{CsvConfig, CsvService};
///
/// let csv = CsvService::new(CsvConfig::default())?;
/// let response = csv.download("report.csv")?.header(["item", "count"]).build()?;
/// assert!(response.status().is_success());
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Debug, Clone)]
pub struct CsvService {
    config: CsvConfig,
}

impl CsvService {
    /// Creates a factory after validating the settings.
    ///
    /// # Errors
    ///
    /// Returns [`ConfigError`] if the CSV controls or upload limits are invalid.
    pub fn new(config: CsvConfig) -> std::result::Result<Self, ConfigError> {
        config.validate()?;
        Ok(Self { config })
    }

    /// Returns the validated application settings.
    pub fn config(&self) -> &CsvConfig {
        &self.config
    }

    /// Creates a buffered download like PHP's `AbstractCsv::download`.
    ///
    /// # Errors
    ///
    /// Returns an error if the filename is invalid for a download.
    pub fn download(&self, filename: impl Into<String>) -> Result<CsvDownload> {
        Ok(CsvDownload::new(filename)?.from_config(&self.config))
    }

    /// Creates a builder for a streamed download like PHP's `AbstractCsv::download`.
    ///
    /// # Errors
    ///
    /// Returns an error if the filename is invalid for a download.
    pub fn stream(&self, filename: impl Into<String>) -> Result<CsvStreamBuilder> {
        Ok(CsvStreamBuilder::new(filename)?.from_config(&self.config))
    }

    /// Creates an uploaded-file reader with the configured controls and limits.
    pub fn upload(&self) -> CsvUpload {
        CsvUpload::new().from_config(&self.config)
    }
}

/// Discovers the [`CsvConfig`] section and registers one [`CsvService`] per Laravel application.
///
/// ```
/// use laravel::Application;
/// use laravel_rust_csv::CsvServiceProvider;
///
/// let _app = Application::configure().with_providers(|providers| {
///     providers.add(CsvServiceProvider::new());
/// }).create();
/// ```
#[derive(Debug, Clone, Copy, Default)]
#[non_exhaustive]
pub struct CsvServiceProvider;

impl CsvServiceProvider {
    /// Creates the Laravel service provider.
    pub const fn new() -> Self {
        Self
    }
}

impl ServiceProvider for CsvServiceProvider {
    fn config(&self, config: &mut Config, env: &Env) {
        config.discover(env!("CARGO_CRATE_NAME"), env);
    }

    fn register(&self, app: &mut Registrar) {
        app.singleton(|app: Container| async move {
            CsvService::new(app.config().section::<CsvConfig>().clone())
                .map_err(|error| laravel::abort_with(500, error.to_string()))
        });
    }

    async fn boot(&self, app: &Container) -> laravel::Result<()> {
        app.resolve::<CsvService>().await?;
        Ok(())
    }
}
