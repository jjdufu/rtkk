//! Inventory data models, group dependency graph construction, and host variable resolution.

mod graph;
mod loader;
mod model;
mod resolver;

pub use loader::{
    EffectiveClusterVars, InMemoryClusterSecrets, LoadedInventory, build_target_configs_for_flat,
    build_target_configs_with_options, deep_merge_json_value, inject_artifact_paths_into_host_vars,
    inventory_from_revision, load_effective_cluster_vars, load_inventory,
    load_inventory_from_cluster_store, load_inventory_from_cluster_store_with_mode,
    load_inventory_from_yaml_str, load_inventory_with_overrides, missing_required_version_keys,
    validate_required_versions_in_flat, validate_scale_add_topology, validate_scale_remove_targets,
};
pub use model::{FlatInventory, GroupConfig, Inventory};
pub use resolver::resolve_inventory;
