//! The agent on a real systemd, the hosts' Ubuntu and systemd in a container: what the in-memory
//! systemd of the integration tests can't show, like the agent replacing itself.

mod fixture;
mod reload;
mod self_deploy;
mod stop;
