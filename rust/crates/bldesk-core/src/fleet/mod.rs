//! Fleet status, power state inference, heatmap, threshold alerts, network map,
//! action labels, advanced features, metrics copy, fleet watch, and distro keys.

pub mod action_labels;
pub mod advanced_features;
pub mod distro_helper;
pub mod fleet_watch;
pub mod heatmap;
pub mod map_footer;
pub mod metrics;
pub mod network_map;
pub mod power_state;
pub mod server_status;
pub mod threshold_alerts;

pub use action_labels::{
    RESTART_NOTE, RESTART_TOAST, UNPUBLISHED_ACTION_NOTE, describe_action_type,
    is_unpublished_action, power_action_summary, restarts_server, unpublished_action_notes,
};
pub use advanced_features::{
    FeatureDescriptor, customer_features, format_machine_type, merge_hidden_features,
    visible_features,
};
pub use distro_helper::logo_key_for_distribution;
pub use fleet_watch::{
    FleetWatchInput, FleetWatchServer, FleetWatchState, LOW_CREDIT_AUD, TrayFleetSummary,
    TrayServerSummary, WatchEvent,
};
pub use heatmap::{
    FleetMetricResult, HEAT_BUCKET_THRESHOLDS, HeatmapBucket, HeatmapCell, HeatmapCellState,
    HeatmapMetric, HeatmapRow, HeatmapServer, HeatmapSort, RATE_FLOOR_KBPS, SampleSetAverage,
    SampleSetLike, build_heatmap_rows, format_rate, heat_bucket, sort_heatmap_rows,
};
pub use map_footer::{CardFooter, FooterRole, card_footer, card_footer_with, estimate_footer};
pub use metrics::{MEMORY_GRAPH_KB, MEMORY_NOT_REPORTED_TEXT};
pub use network_map::{
    EdgeKind, INTERNET_ID, LB_H, LB_W, Layout, LayoutColumn, LayoutEdge, LayoutGroup, LayoutNode,
    MapLb, MapServer, MapVpc, NODE_H, NODE_W, NodeKind, fit_transform, layout_topology, lb_node_id,
    server_node_id,
};
pub use power_state::{
    CONFIRM_DELAY_MS, OVERRIDE_TTL_MS, PowerObservation, PowerSource, PowerState, STALE_AFTER_MS,
    SWEEP_INTERVAL_MS, effective_status, infer_from_sample, merge_power_observations,
};
pub use server_status::{
    ARCHIVE_HINT, StatusPresentation, StatusTone, compare_servers_for_list, describe_status,
};
pub use threshold_alerts::{
    AlertChange, AlertEdit, AlertValueLimits, RaisedAlert, ThresholdAlert, ThresholdAlertRequest,
    alert_count_label, alert_summary, alert_value_limits, apply_alert_edit, describe_raised_alert,
    describe_reached_alert, describe_rule, format_alert_value, is_alert_exceeded,
    pending_alert_changes, raised_alerts, short_unit,
};

#[cfg(test)]
mod tests;
