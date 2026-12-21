//! `continuo`, the formal command line of Continuo v2 (D1). Every command, including
//! `continuo mcp` used by agents and the local Web bridge, goes through `Service::call`.
//! The 0.7 commands, the SSH bridge and the process supervisor entry were removed in D1.
mod v2;

fn main() {
    std::process::exit(v2::main());
}
