//! Own startup through actual completion, including an abandoned result handoff.
use crate::{App, DirectoryLifetime, Startup};
use ch_core::runtime::{Core, CoreConfig, DataDirectoryLock, NewAccount};
use std::sync::Arc;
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
                let _directory = directory;
                core.shutdown().await;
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

pub(super) async fn open(
    config: CoreConfig,
    demo: Option<TempDir>,
    account: Option<NewAccount>,
    #[cfg(test)] probe: Option<Arc<tests::Probe>>,
) -> Startup<App> {
    let mut opening = begin(config, demo, account, #[cfg(test)] probe).await
        .map_err(|_| std::io::Error::other("application startup was interrupted"))??;
    let Some(Owner::App(app)) = opening.0.take() else { unreachable!() };
    Ok(*app)
}

fn begin(
    config: CoreConfig,
    demo: Option<TempDir>,
    account: Option<NewAccount>,
    #[cfg(test)] probe: Option<Arc<tests::Probe>>,
) -> oneshot::Receiver<Startup<Opening>> {
    let (send, receive) = oneshot::channel();
    // Deliberately detached from the requesting task, just like App teardown.
    tokio::spawn(async move {
        let result = owned(config, demo, account, #[cfg(test)] probe.clone()).await;
        // Keep the real owner IN the channel too: send success does not mean
        // the requester polled its result before being cancelled.
        let _ = send.send(result);
        #[cfg(test)]
        if let Some(p) = &probe { p.wait("buffered").await; }
    });
    receive
}

async fn owned(
    mut config: CoreConfig,
    demo: Option<TempDir>,
    account: Option<NewAccount>,
    #[cfg(test)] probe: Option<Arc<tests::Probe>>,
) -> Startup<Opening> {
    let directory = (Arc::new(DataDirectoryLock::acquire(&config.data_dir)?), demo.map(Arc::new));
    #[cfg(test)]
    if let Some(p) = &probe { p.wait("locked").await; }
    config.autostart = false;
    let core = Arc::new(Core::open(config).await?);
    let mut opening = Opening(Some(Owner::Core(core.clone(), directory.clone())));
    let result: Startup<()> = async {
        #[cfg(test)]
        if let Some(p) = &probe {
            *p.core.lock().unwrap() = Arc::downgrade(&core);
            p.wait("core").await;
        }
        #[cfg(target_os = "linux")]
        directory.0.check_for(core.data_dir())?;
        let app = App::assemble(core, directory).await?;
        opening.0 = Some(Owner::App(Box::new(app)));
        let Some(Owner::App(app)) = &opening.0 else { unreachable!() };
        app.outbox.start()?;
        app.core.accounts().start_wanted().await?;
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

#[cfg(test)]
mod tests;
