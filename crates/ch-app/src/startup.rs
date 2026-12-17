//! Own startup through actual completion, including an abandoned result handoff.
use crate::{App, DirectoryLifetime, Startup};
use ch_core::runtime::{Core, CoreConfig, DataDirectoryLock, NewAccount};
use std::{path::{Path, PathBuf}, sync::Arc};
use ch_core::secrets::KeyringSecretStore;
use tempfile::TempDir;
use tokio::sync::oneshot;

// Neither variant is a physical completion/cleanup permission. It only retains
// actual owners while the existing Core/App shutdown drains their actual work.
enum Owner {
    Core(Arc<Core>, DirectoryLifetime),
    App(Box<App>),
}
impl Owner {
    async fn shutdown(self) {
        match self {
            Self::Core(core, directory) => {
                core.shutdown().await;
                drop(core);
                drop(directory);
            }
            Self::App(app) => app.shutdown().await,
        }
    }
}
struct Opening(Option<Owner>);
impl Drop for Opening {
    fn drop(&mut self) {
        if let Some(owner) = self.0.take() {
            // This guard exists only inside the owned startup task. Unwinding
            // must not drop the real directory before Core/App work has drained.
            tokio::spawn(owner.shutdown());
        }
    }
}

enum Configuration {
    Configured(Box<CoreConfig>),
    Desktop { data: PathBuf, builtin: PathBuf },
}

impl From<CoreConfig> for Configuration {
    fn from(config: CoreConfig) -> Self {
        Self::Configured(Box::new(config))
    }
}

impl Configuration {
    fn data_dir(&self) -> &Path {
        match self {
            Self::Configured(config) => &config.data_dir,
            Self::Desktop { data, .. } => data,
        }
    }
}

pub(super) async fn open(
    config: CoreConfig,
    demo: Option<TempDir>,
    account: Option<NewAccount>,
    #[cfg(test)] probe: Option<Arc<tests::Probe>>,
) -> Startup<App> {
    receive(begin(config, demo, account, #[cfg(test)] probe)).await
}

pub(super) async fn open_desktop(data: PathBuf, builtin: PathBuf) -> Startup<App> {
    receive(begin(Configuration::Desktop { data, builtin }, None, None, #[cfg(test)] None)).await
}

async fn receive(started: oneshot::Receiver<Startup<Opening>>) -> Startup<App> {
    let mut opening = started.await
        .map_err(|_| std::io::Error::other("application startup was interrupted"))??;
    let Some(Owner::App(app)) = opening.0.take() else { unreachable!() };
    Ok(*app)
}

fn begin(
    config: impl Into<Configuration>,
    demo: Option<TempDir>,
    account: Option<NewAccount>,
    #[cfg(test)] probe: Option<Arc<tests::Probe>>,
) -> oneshot::Receiver<Startup<Opening>> {
    let config = config.into();
    let (send, receive) = oneshot::channel();
    // Deliberately detached from the requesting task, just like App teardown.
    tokio::spawn(async move {
        let result = owned(config, demo, account, &send, #[cfg(test)] probe.clone()).await;
        // Keep the real owner IN the channel too: send success does not mean
        // the requester polled its result before being cancelled.
        let _ = send.send(result);
        #[cfg(test)]
        if let Some(p) = &probe { p.wait("buffered").await; }
    });
    receive
}

async fn owned(
    config: Configuration,
    demo: Option<TempDir>,
    account: Option<NewAccount>,
    send: &oneshot::Sender<Startup<Opening>>,
    #[cfg(test)] probe: Option<Arc<tests::Probe>>,
) -> Startup<Opening> {
    let directory = (Arc::new(DataDirectoryLock::acquire(config.data_dir())?), demo.map(Arc::new));
    #[cfg(test)]
    if let Some(p) = &probe { p.wait("locked").await; }
    require_request(send)?;
    let mut config = match config {
        Configuration::Configured(config) => *config,
        Configuration::Desktop { data, builtin } => {
            let store = KeyringSecretStore::open_for_profile(directory.0.clone()).await?;
            require_request(send)?;
            let mut config = CoreConfig::new(data, Arc::new(store));
            config.builtin_plugins_dir = Some(builtin);
            config
        }
    };
    config.autostart = false;
    config.ingest.local_activity_enabled = Some(crate::preferences::track_last_seen);
    #[cfg(target_os="linux")]
    {config.directory_lock=Some(directory.0.clone());}
    let core = Arc::new(Core::open(config).await?);
    let mut opening = Opening(Some(Owner::Core(core.clone(), directory.clone())));
    let result: Startup<()> = async {
        #[cfg(test)]
        if let Some(p) = &probe {
            *p.core.lock().unwrap() = Arc::downgrade(&core);
            p.wait("core").await;
        }
        require_request(send)?;
        let app = App::assemble(core, directory).await?;
        opening.0 = Some(Owner::App(Box::new(app)));
        let Some(Owner::App(app)) = &opening.0 else { unreachable!() };
        require_request(send)?;
        app.outbox.start()?;
        app.core.accounts().start_wanted().await?;
        require_request(send)?;
        if let Some(account) = account {
            app.core.accounts().add(account).await?;
        }
        #[cfg(test)]
        if let Some(p) = &probe {
            *p.stop.lock().unwrap() = Some(app.shutdown_signal());
            p.wait("ready").await;
        }
        Ok(())
    }.await;
    if let Err(error) = result {
        if let Some(owner) = opening.0.take() { owner.shutdown().await; }
        return Err(error);
    }
    Ok(opening)
}

// Caller loss is only a negative admission check at settled startup boundaries;
// never cancel an in-flight Core/DB/native worker to synthesize its completion.
fn require_request(send: &oneshot::Sender<Startup<Opening>>) -> Startup<()> {
    if send.is_closed() {
        Err(std::io::Error::new(std::io::ErrorKind::Interrupted, "application startup was abandoned").into())
    } else { Ok(()) }
}

#[cfg(test)]
mod tests;
