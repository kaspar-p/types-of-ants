use anyhow::Context;

/// How the service checks and loads a config. The real one runs nginx's own commands, which may go
/// through `docker exec` when nginx is in a container.
#[async_trait::async_trait]
pub trait Nginx: Send + Sync {
    /// `nginx -t`: whether the whole config, with the newly written routes, is valid.
    async fn test(&self) -> Result<(), anyhow::Error>;
    /// `nginx -s reload`: start serving the config.
    async fn reload(&self) -> Result<(), anyhow::Error>;
}

/// Runs a command for each step, e.g. `docker exec ant-gateway nginx -t`.
pub struct CommandNginx {
    pub test: Vec<String>,
    pub reload: Vec<String>,
}

async fn run(command: &[String]) -> Result<(), anyhow::Error> {
    let (program, args) = command.split_first().context("empty command")?;
    let output = tokio::process::Command::new(program)
        .args(args)
        .output()
        .await
        .with_context(|| format!("run {}", command.join(" ")))?;
    if !output.status.success() {
        anyhow::bail!(
            "{} failed: {}",
            command.join(" "),
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(())
}

#[async_trait::async_trait]
impl Nginx for CommandNginx {
    async fn test(&self) -> Result<(), anyhow::Error> {
        run(&self.test).await
    }

    async fn reload(&self) -> Result<(), anyhow::Error> {
        run(&self.reload).await
    }
}
