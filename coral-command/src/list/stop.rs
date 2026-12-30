use std::{path::PathBuf, sync::Arc};

use coral_protocol::packets::play::chat::builder::ChatBuilder;
use tokio::sync::broadcast::Sender;

use crate::{Command, CommandResult, make_handler};

pub fn command(stop_tx: Arc<Sender<Option<PathBuf>>>) -> Command {
    Command {
        name: "stop",
        aliases: vec!["shutdown"],
        description: "Save the world and shut the server down",
        usage: "/stop",
        handler: make_handler(move |ctx| {
            let stop_tx = stop_tx.clone();
            async move {
                if !ctx.is_op {
                    return CommandResult::NoPermission;
                }
                if stop_tx.send(None).is_err() {
                    return CommandResult::Error(
                        "Nothing is listening for a shutdown; the server was started oddly."
                            .to_string(),
                    );
                }
                CommandResult::Success(ChatBuilder::plain_json(
                    "Stopping the server: saving the world first.",
                ))
            }
        }),
    }
}
