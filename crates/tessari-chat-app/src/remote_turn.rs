//! Birth-site remote SSH tool dispatch for `Remote` chats (`SH3`).

use std::sync::Arc;

use serde::Deserialize;
use tessari_chat_infrastructure::ssh_transport::SshTransport;
use tessari_chat_storage::ssh_hosts::SshHostService;
use tessari_chat_types::RemoteTarget;

#[derive(Deserialize)]
struct RemoteBashArgs {
    command: String,
}

pub(crate) async fn execute_remote_ssh_tool(
    name: &str,
    arguments: &str,
    target: &RemoteTarget,
    ssh_hosts: Option<&SshHostService>,
    ssh_transport: &Arc<dyn SshTransport>,
) -> String {
    if name != "bash" {
        return format!(
            "error: tool '{name}' is not available for Remote SSH folders in this version; use bash over SSH or switch the chat folder back to Local (0 local commands executed)"
        );
    }
    let parsed = serde_json::from_str::<RemoteBashArgs>(arguments);
    let Ok(args) = parsed else {
        return "error: remote bash requires a non-empty 'command' string (0 local commands executed)"
            .to_string();
    };
    if args.command.trim().is_empty() {
        return "error: remote bash requires a non-empty 'command' string (0 local commands executed)"
            .to_string();
    }
    let host = match ssh_hosts {
        Some(service) => match service.get(&target.host_id).await {
            Ok(Some(h)) => h,
            _ => {
                return "error: remote SSH host unavailable for this chat (0 local commands executed)"
                    .to_string()
            }
        },
        None => {
            return "error: remote SSH host unavailable for this chat (0 local commands executed)"
                .to_string()
        }
    };
    match ssh_transport
        .run_ssh_command(&host, &target.remote_dir, &args.command)
        .await
    {
        Ok(stdout) => stdout,
        Err(err) => {
            format!("error: remote SSH execution failed: {err} (0 local commands executed)")
        }
    }
}
