use std::path::Path;

use crate::repository::commands::model::{CommandError, Upstream};
use crate::repository::commands::upstream::validate_push;

pub fn push(root: impl AsRef<Path>, target: &Upstream) -> Result<(), CommandError> {
    let git = validate_push(root, target)?;
    let refspec = format!("{}:{}", target.branch, target.destination);
    let mirror = format!("remote.{}.mirror=false", target.remote);
    git.checked(
        "push the current branch",
        git.command()
            .env_remove("GIT_ASKPASS")
            .env("SSH_ASKPASS_REQUIRE", "never")
            .args(["-c", "core.askPass=", "-c", "credential.interactive=false", "-c", &mirror])
            .args([
                "push",
                "--no-force",
                "--no-force-with-lease",
                "--no-follow-tags",
                "--recurse-submodules=no",
                "--",
                &target.remote,
                &refspec,
            ]),
    )?;
    Ok(())
}
