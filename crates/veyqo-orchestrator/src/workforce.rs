//! Build the workforce registry from configuration.

use veyqo_core::{Availability, Config, Employee};

/// Build employee records from the `[[employees]]` entries in config.
///
/// The role is always included in the employee capabilities. If the config
/// entry lists no capabilities, the role is the only capability.
pub fn employees_from_config(config: &Config) -> Vec<Employee> {
    config
        .employees
        .iter()
        .map(|entry| {
            let mut capabilities = if entry.capabilities.is_empty() {
                vec![entry.role.clone()]
            } else {
                entry.capabilities.clone()
            };
            if !capabilities.contains(&entry.role) {
                capabilities.push(entry.role.clone());
            }

            let mut employee = Employee::new(
                entry.id.clone(),
                entry.agent.clone(),
                vec![entry.role.clone()],
                capabilities,
            );
            if !entry.enabled {
                employee.availability = Availability::Disabled;
            }
            employee
        })
        .collect()
}
