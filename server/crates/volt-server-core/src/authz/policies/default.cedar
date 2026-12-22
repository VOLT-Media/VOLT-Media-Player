permit(principal == Role::"admin", action, resource);

permit(
    principal == Role::"operator",
    action in [Action::"operations_read", Action::"operations_manage", Action::"backups_manage", Action::"server_lifecycle_manage"],
    resource
);

permit(principal == GlobalEntitlement::"users_read", action == Action::"users_read", resource);
permit(principal == GlobalEntitlement::"users_manage", action == Action::"users_manage", resource);
permit(principal == GlobalEntitlement::"library_admin", action in [
    Action::"library_browse",
    Action::"library_play",
    Action::"library_download",
    Action::"library_metadata_manage",
    Action::"library_delete_content",
    Action::"library_manage"
], resource);
permit(principal == GlobalEntitlement::"library_watch_all", action in [
    Action::"library_browse",
    Action::"library_play",
    Action::"library_download"
], resource);
permit(principal == GlobalEntitlement::"sessions_view_any", action == Action::"sessions_view", resource);
permit(principal == GlobalEntitlement::"sessions_control_any", action in [Action::"sessions_view", Action::"sessions_control"], resource);
permit(principal == GlobalEntitlement::"playback_control_any", action == Action::"playback_control", resource);
permit(principal == GlobalEntitlement::"devices_view_any", action == Action::"devices_view", resource);
permit(principal == GlobalEntitlement::"devices_manage_any", action in [Action::"devices_view", Action::"devices_manage", Action::"notifications_manage"], resource);
permit(principal == GlobalEntitlement::"notifications_manage_any", action == Action::"notifications_manage", resource);
permit(principal == GlobalEntitlement::"metadata_manage_any", action == Action::"library_metadata_manage", resource);
permit(principal == GlobalEntitlement::"operations_read", action == Action::"operations_read", resource);
permit(principal == GlobalEntitlement::"operations_manage", action == Action::"operations_manage", resource);
permit(principal == GlobalEntitlement::"plugins_manage", action == Action::"plugins_manage", resource);
permit(principal == GlobalEntitlement::"backups_manage", action == Action::"backups_manage", resource);
permit(principal == GlobalEntitlement::"server_lifecycle_manage", action == Action::"server_lifecycle_manage", resource);
