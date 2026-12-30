use tokio::{
    io::{AsyncBufReadExt, BufReader},
    process::Child,
    task::JoinHandle,
};

use tracing::debug;

pub fn prefix_log(prefix: &str, child: &mut Child) -> Result<Vec<JoinHandle<()>>, anyhow::Error> {
    let stdout = child.stdout.take().expect("failed to take stdout");
    let stderr = child.stderr.take().expect("failed to take stderr");
    let mut stdout_reader = BufReader::new(stdout).lines();
    let mut stderr_reader = BufReader::new(stderr).lines();

    let stdout_task = {
        let prefix = prefix.to_string();
        tokio::spawn(async move {
            while let Ok(Some(line)) = stdout_reader.next_line().await {
                debug!("[{prefix} stdout] {}", line);
            }
        })
    };

    let stderr_task = {
        let prefix = prefix.to_string();
        tokio::spawn(async move {
            while let Ok(Some(line)) = stderr_reader.next_line().await {
                debug!("[{prefix} stderr] {}", line);
            }
        })
    };

    Ok(vec![stdout_task, stderr_task])
}

#[cfg(test)]
mod test {
    use std::process::Stdio;

    use tracing_test::traced_test;

    use super::prefix_log;

    #[traced_test]
    #[tokio::test]
    async fn prefix_log_names_each_line_by_the_stream_it_came_from() {
        let mut child = tokio::process::Command::new("sh")
            .args(["-c", "echo to-out; echo to-err >&2"])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();

        let handles = prefix_log("sh", &mut child).unwrap();
        child.wait().await.unwrap();
        for handle in handles {
            handle.await.unwrap();
        }

        assert!(logs_contain("[sh stdout] to-out"));
        assert!(logs_contain("[sh stderr] to-err"));
    }
}
