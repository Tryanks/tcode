namespace Tcode;

internal static class DeliveryPolicy
{
    internal const int MaxItems = 256;
    internal const int MaxBytes = 8 * 1024 * 1024;

    internal static bool Save(string type) => type is not
        ("ask_side_question" or "configure_browser" or "set_host_token" or "verify_host_token" or "set_profile_secret" or "create_third_party_profile"
        or "submit_provider_login_code" or "terminal_input" or "set_terminal_height" or "resize_terminal"
        or "preview_reply" or "report_preview_tabs" or "report_preview_input" or "shutdown_all_and_flush"
        or "open_latest_session" or "refresh_host_credentials" or "run_pull_request_action" or "preview_rewind"
        or "refresh_provider_status" or "refresh_provider_usage" or "check_provider_versions" or "measure_disk_usage"
        or "refresh_acp_registry" or "refresh_models" or "refresh_acp_catalog" or "refresh_provider_plugins"
        or "load_branches");
}
