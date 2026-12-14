//! Inventory data models, group dependency graph construction, and host variable resolution.

mod graph;
mod loader;
mod model;
mod resolver;

pub use loader::{
    InMemoryClusterSecrets, LoadedInventory, build_target_configs_for_flat,
    build_target_configs_with_options, inventory_from_revision, load_inventory,
    load_inventory_from_cluster_store, load_inventory_from_yaml_str, load_inventory_with_overrides,
    validate_scale_add_topology, validate_scale_remove_targets,
};
pub use model::{FlatInventory, GroupConfig, Inventory};
pub use resolver::resolve_inventory;
