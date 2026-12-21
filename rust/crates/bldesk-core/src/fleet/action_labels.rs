//! Human-readable names and confirmation notes for BinaryLane action types.

/// Format a snake_case action type into prose with acronym casing.
pub fn describe_action_type(action_type: &str) -> String {
    if action_type.is_empty() {
        return "Server action".to_string();
    }
    action_type
        .split('_')
        .map(|word| match word.to_ascii_lowercase().as_str() {
            "ipv4" => "IPv4".to_string(),
            "ipv6" => "IPv6".to_string(),
            "vpc" => "VPC".to_string(),
            "ssh" => "SSH".to_string(),
            "dns" => "DNS".to_string(),
            "ip" => "IP".to_string(),
            "os" => "OS".to_string(),
            "id" => "ID".to_string(),
            "cpu" => "CPU".to_string(),
            "url" => "URL".to_string(),
            _ => {
                let mut chars = word.chars();
                match chars.next() {
                    None => String::new(),
                    Some(first) => format!("{}{}", first.to_uppercase(), chars.as_str()),
                }
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Actions BLDesk sends that BinaryLane's public API reference does not list (AGENTS.md #129).
const UNPUBLISHED_ACTIONS: &[&str] = &["enable_rescue_mode"];

pub const UNPUBLISHED_ACTION_NOTE: &str =
    "This action is not in BinaryLane's public API reference, so its behaviour is not documented there and it could change or stop working.";

pub fn is_unpublished_action(action_type: &str) -> bool {
    UNPUBLISHED_ACTIONS.contains(&action_type)
}

/// The note to show in a confirmation for an action the public reference does not list, or none.
pub fn unpublished_action_notes(action_type: &str) -> Option<Vec<&'static str>> {
    if is_unpublished_action(action_type) {
        Some(vec![UNPUBLISHED_ACTION_NOTE])
    } else {
        None
    }
}

/// Network changes BinaryLane carries out by restarting the server.
const RESTARTING_ACTIONS: &[&str] = &[
    "change_network",
    "change_separate_private_network_interface",
    "change_vpc_ipv4",
];

pub fn restarts_server(action_type: Option<&str>) -> bool {
    action_type.is_some_and(|t| RESTARTING_ACTIONS.contains(&t))
}

/// The warning in a confirmation for a change that restarts the server.
pub const RESTART_NOTE: &str =
    "A running server is restarted to do this: BinaryLane shuts it down, makes the change and starts it again, so everything running on it stops and starts again.";

/// What the toast says while such a change is being applied.
pub const RESTART_TOAST: &str = "Applying this change. A running server is restarted to do it.";

/// One honest sentence per power action, for the confirm dialog.
pub fn power_action_summary(action_type: &str) -> String {
    match action_type {
        "reboot" => "Asks the OS to restart cleanly (ACPI). The server is back within a minute or two if the OS cooperates.".to_string(),
        "shutdown" => "Sends an ACPI shutdown signal. The OS decides whether to honour it \u{2014} BinaryLane reports the signal delivered, not the server off.".to_string(),
        "power_off" => "Cuts power at the hypervisor. Equivalent to pulling the plug: anything unsaved in the guest is lost.".to_string(),
        "power_cycle" => "Cuts power at the hypervisor and starts the server again. Equivalent to pulling the plug and reconnecting it.".to_string(),
        "power_on" => "Starts the server.".to_string(),
        other => format!("Submits \"{}\" to BinaryLane.", describe_action_type(other)),
    }
}
