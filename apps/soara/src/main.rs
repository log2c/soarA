//! soarA 原生入口；仅在这里把业务端口与具体基础设施组装在一起。
#![cfg_attr(
    all(target_os = "windows", feature = "ui-gpui-kit"),
    windows_subsystem = "windows"
)]

#[cfg(all(feature = "ui-ratatui", feature = "ui-gpui-kit"))]
compile_error!("features `ui-ratatui` and `ui-gpui-kit` are mutually exclusive");
#[cfg(not(any(feature = "ui-ratatui", feature = "ui-gpui-kit")))]
compile_error!("enable exactly one UI feature: `ui-ratatui` or `ui-gpui-kit`");

mod services;
mod startup_diagnostics;

use anyhow::{Context, Result};
use soara_application::{Application, ApplicationOptions, ui::SettingsSurface};
use startup_diagnostics::StartupDiagnostics;
use std::{ffi::OsString, path::PathBuf, sync::Arc, time::Duration};

#[cfg(feature = "ui-ratatui")]
const SETTINGS_SURFACE: SettingsSurface = SettingsSurface::Ratatui;
#[cfg(feature = "ui-gpui-kit")]
const SETTINGS_SURFACE: SettingsSurface = SettingsSurface::GpuiKit;

#[cfg(feature = "ui-ratatui")]
const UI_VARIANT: &str = "ratatui";
#[cfg(feature = "ui-gpui-kit")]
const UI_VARIANT: &str = "gpui-kit";

#[cfg(feature = "ui-ratatui")]
const UPDATE_LAUNCH_MODE: soara_platform::system::UpdateLaunchMode =
    soara_platform::system::UpdateLaunchMode::Ratatui;
#[cfg(feature = "ui-gpui-kit")]
const UPDATE_LAUNCH_MODE: soara_platform::system::UpdateLaunchMode =
    soara_platform::system::UpdateLaunchMode::GpuiKit;

fn main() -> Result<()> {
    let raw_arguments: Vec<OsString> = std::env::args_os().skip(1).collect();
    if raw_arguments.first().is_some_and(|argument| {
        argument == std::ffi::OsStr::new(soara_platform::system::APPLY_UPDATE_ARGUMENT)
    }) {
        return apply_update_helper(&raw_arguments);
    }
    #[cfg(all(windows, feature = "ui-ratatui"))]
    if std::env::var_os(soara_platform::system::UPDATE_CONSOLE_ENV).as_deref()
        == Some(std::ffi::OsStr::new("1"))
    {
        soara_platform::system::reopen_update_console()
            .context("无法连接更新后新建的终端控制台，请手动重新打开 SoarA")?;
    }
    // Package scripts use a file rather than stdout so this also works for the
    // Windows GUI-subsystem build, where no console is attached.
    if raw_arguments
        .first()
        .is_some_and(|argument| argument == std::ffi::OsStr::new("--write-build-variant"))
    {
        let destination = raw_arguments
            .get(1)
            .filter(|_| raw_arguments.len() == 2)
            .context("--write-build-variant 需要且只接受一个文件路径")?;
        write_build_variant(PathBuf::from(destination.as_os_str()))?;
        return Ok(());
    }
    schedule_update_helper_cleanup();
    let arguments: Vec<String> = raw_arguments
        .iter()
        .map(|argument| argument.to_string_lossy().into_owned())
        .collect();
    if arguments.iter().any(|arg| arg == "--help" || arg == "-h") {
        println!(
            "soarA {}\n\n用法：soara [--data-dir PATH] [--offline] [--no-cloud-sync] [--settings] [--market] [--check] [--import-legacy PATH]\n\n默认打开交互式行情界面\n--settings 启动时打开设置页\n--market 启动时打开市场页\n--data-dir 使用隔离配置与自选目录，不访问已有配置\n--offline 离线打开界面\n--no-cloud-sync 禁用自动 Gist 同步与自动更新检查\n--check 仅验证配置及行情链路，不打开界面\n--import-legacy PATH 显式合并旧 data.yaml 到 watchlist.yaml 后退出，保留源文件及已有自选",
            env!("CARGO_PKG_VERSION")
        );
        return Ok(());
    }
    let data_dir = arguments
        .iter()
        .position(|arg| arg == "--data-dir")
        .map(|index| {
            arguments
                .get(index + 1)
                .filter(|value| !value.starts_with("--"))
                .map(PathBuf::from)
                .context("--data-dir 需要目录路径")
        })
        .transpose()?;
    let paths = services::Services::resolve_paths(data_dir.clone())?;
    // Import is a local one-shot operation: no service/config bootstrap, TUI or network.
    if let Some(index) = raw_arguments
        .iter()
        .position(|arg| arg == "--import-legacy")
    {
        let source = raw_arguments
            .get(index + 1)
            .filter(|value| !value.to_string_lossy().starts_with("--"))
            .map(PathBuf::from)
            .context("--import-legacy 需要旧 data.yaml 路径")?;
        let parent = paths.data_file.parent().context("自选数据路径缺少父目录")?;
        std::fs::create_dir_all(parent).context("无法创建实例目录")?;
        let _instance =
            soara_platform::instance::SingleInstance::acquire(parent.join("soarA.lock"))
                .context("soarA 已在运行，或无法创建实例锁")?;
        let report = soara_infrastructure::DataStore::new(paths.data_file).import_legacy(source)?;
        println!("{}", report.summary());
        return Ok(());
    }
    let diagnostics = StartupDiagnostics::install(&paths.log_dir)?;
    let options = ApplicationOptions {
        offline: arguments.iter().any(|arg| arg == "--offline"),
        disable_cloud_sync: data_dir.is_some()
            || arguments.iter().any(|arg| arg == "--no-cloud-sync"),
        show_settings: arguments.iter().any(|arg| arg == "--settings"),
        show_market: arguments.iter().any(|arg| arg == "--market"),
        settings_surface: SETTINGS_SURFACE,
    };
    let result = services::Services::with_resources(
        paths,
        diagnostics.logger.clone(),
        diagnostics.session.clone(),
    )
    .and_then(|services| {
        run(
            Arc::new(services),
            options,
            arguments.iter().any(|arg| arg == "--check"),
            &diagnostics,
        )
    });
    match &result {
        Ok(()) => diagnostics.record_event("application_exit status=ok"),
        Err(error) => diagnostics.record_error("main", &format!("{error:#}")),
    }
    result
}

fn write_build_variant(destination: PathBuf) -> Result<()> {
    std::fs::write(&destination, format!("{UI_VARIANT}\n"))
        .with_context(|| format!("无法写入 UI 构建变体元数据：{}", destination.display()))
}

fn schedule_update_helper_cleanup() {
    let Ok(executable) = soara_platform::system::current_executable() else {
        return;
    };
    let _ = std::thread::Builder::new()
        .name("update-helper-cleanup".into())
        .spawn(move || {
            for _ in 0..8 {
                match soara_platform::system::cleanup_update_helpers(&executable) {
                    Ok(false) | Err(_) => break,
                    Ok(true) => std::thread::sleep(Duration::from_millis(250)),
                }
            }
        });
}

fn parse_update_helper_request(
    arguments: &[OsString],
) -> Result<soara_platform::system::UpdateApplyRequest> {
    use soara_platform::system::{
        APPLY_UPDATE_ARGUMENT, UPDATE_LAUNCH_ARGUMENTS_MARKER, UPDATE_LAUNCH_MODE_ARGUMENT,
        UPDATE_PARENT_PID_ARGUMENT, UPDATE_STAGING_ARGUMENT, UPDATE_TARGET_ARGUMENT,
        UPDATE_WORKING_DIR_ARGUMENT, UpdateApplyRequest, UpdateLaunchMode,
    };
    if arguments.first().map(OsString::as_os_str)
        != Some(std::ffi::OsStr::new(APPLY_UPDATE_ARGUMENT))
    {
        anyhow::bail!("更新 helper 参数无效");
    }
    let marker = arguments
        .iter()
        .position(|argument| argument == std::ffi::OsStr::new(UPDATE_LAUNCH_ARGUMENTS_MARKER))
        .context("更新 helper 缺少启动参数标记")?;
    let metadata = &arguments[..marker];
    let value_after = |name: &str| {
        metadata
            .iter()
            .position(|argument| argument == std::ffi::OsStr::new(name))
            .and_then(|index| metadata.get(index + 1))
            .cloned()
    };
    let staged_bundle = value_after(UPDATE_STAGING_ARGUMENT)
        .map(PathBuf::from)
        .context("更新 helper 缺少 staging 路径")?;
    let target_bundle = value_after(UPDATE_TARGET_ARGUMENT)
        .map(PathBuf::from)
        .context("更新 helper 缺少目标路径")?;
    let parent_pid = value_after(UPDATE_PARENT_PID_ARGUMENT)
        .context("更新 helper 缺少父进程")?
        .to_string_lossy()
        .parse::<u32>()
        .context("更新 helper 父进程无效")?;
    let launch_mode = UpdateLaunchMode::parse(
        &value_after(UPDATE_LAUNCH_MODE_ARGUMENT).context("更新 helper 缺少 UI 启动模式")?,
    )?;
    let working_dir = value_after(UPDATE_WORKING_DIR_ARGUMENT).map(PathBuf::from);
    Ok(UpdateApplyRequest {
        staged_bundle,
        target_bundle,
        parent_pid,
        launch_args: arguments[marker + 1..].to_vec(),
        launch_mode,
        working_dir,
    })
}

fn apply_update_helper(arguments: &[OsString]) -> Result<()> {
    let request = parse_update_helper_request(arguments)?;
    match soara_platform::system::apply_update_and_restart(&request) {
        Ok(_) => Ok(()),
        Err(error) => {
            // Replacement restores the old bundle before returning an error.
            // Reopen it with exactly the same console/desktop handoff used for
            // the updated application, including terminal startup validation.
            let reopen = soara_platform::system::launch_application_bundle(
                &request.target_bundle,
                &request.launch_args,
                request.working_dir.as_deref(),
                request.launch_mode,
            );
            let detail = match reopen {
                Ok(_) => format!("更新失败，已重新打开原安装：{error}"),
                Err(reopen_error) => format!(
                    "更新失败：{error}；无法重新打开原安装：{reopen_error}；请手动打开 SoarA，下载包已保留"
                ),
            };
            // The helper is detached from the original UI. Persist its failure
            // so a failed desktop handoff is not silently lost with null stdio.
            if let Some(parent) = request.target_bundle.parent() {
                let _ = std::fs::write(parent.join(".soara-update-error.log"), &detail);
            }
            Err(anyhow::anyhow!(detail))
        }
    }
}

fn run(
    services: Arc<services::Services>,
    options: ApplicationOptions,
    check: bool,
    diagnostics: &StartupDiagnostics,
) -> Result<()> {
    let _instance = soara_platform::instance::SingleInstance::acquire(services.instance_path())
        .context("soarA 已在运行，或无法创建实例锁")?;
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .thread_name("soara-worker")
        .build()
        .context("无法创建后台运行时")?;
    let result = {
        let _runtime_guard = runtime.enter();
        if check {
            runtime.block_on(services.check(options.offline))
        } else {
            let (bridge, mut task) = Application::new(services, options.clone()).start();
            let command_bridge = bridge.clone();
            #[cfg(feature = "ui-ratatui")]
            let ui_result = {
                let launch_page = if options.show_settings {
                    soara_ui_ratatui::Page::Settings
                } else if options.show_market {
                    soara_ui_ratatui::Page::Market
                } else {
                    soara_ui_ratatui::Page::Quotes
                };
                soara_ui_ratatui::run(bridge, launch_page).map_err(anyhow::Error::from)
            };
            #[cfg(feature = "ui-gpui-kit")]
            let ui_result = soara_ui_gpui_kit::run(bridge);
            let _ = command_bridge.send(soara_application::ui::UiCommand::Quit);
            let shutdown_result = runtime.block_on(async {
                match tokio::time::timeout(Duration::from_secs(3), &mut task).await {
                    Ok(Ok(())) => {
                        diagnostics.record_event("application_task_finished status=ok");
                        Ok(())
                    }
                    Ok(Err(error)) => {
                        diagnostics.record_error("application_task_join", &error.to_string());
                        Err(anyhow::anyhow!("后台应用任务退出失败：{error}"))
                    }
                    Err(_) => {
                        task.abort();
                        diagnostics.record_error(
                            "application_shutdown_timeout",
                            "后台应用任务关闭超过 3 秒",
                        );
                        Err(anyhow::anyhow!("后台应用任务关闭超过 3 秒"))
                    }
                }
            });
            match (ui_result, shutdown_result) {
                (Err(ui_error), Err(shutdown_error)) => Err(anyhow::anyhow!(
                    "界面退出失败：{ui_error:#}；后台关闭失败：{shutdown_error:#}"
                )),
                (Err(error), Ok(())) | (Ok(()), Err(error)) => Err(error),
                (Ok(()), Ok(())) => Ok(()),
            }
        }
    };
    // A failed logger or an outstanding blocking task must not defeat the exit deadline.
    runtime.shutdown_timeout(Duration::from_millis(250));
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn update_helper_preserves_ui_mode_and_original_argument_boundaries() {
        use soara_platform::system::*;
        for mode in [UpdateLaunchMode::Ratatui, UpdateLaunchMode::GpuiKit] {
            let arguments: Vec<OsString> = [
                APPLY_UPDATE_ARGUMENT,
                UPDATE_STAGING_ARGUMENT,
                "staging path",
                UPDATE_TARGET_ARGUMENT,
                "target path",
                UPDATE_PARENT_PID_ARGUMENT,
                "123",
                UPDATE_LAUNCH_MODE_ARGUMENT,
                mode.as_str(),
                UPDATE_WORKING_DIR_ARGUMENT,
                "working directory",
                UPDATE_LAUNCH_ARGUMENTS_MARKER,
                "--data-dir",
                "data path; $(literal)",
                UPDATE_LAUNCH_MODE_ARGUMENT,
                "not-helper-metadata",
            ]
            .into_iter()
            .map(OsString::from)
            .collect();
            let request = parse_update_helper_request(&arguments).unwrap();
            assert_eq!(request.launch_mode, mode);
            assert_eq!(request.parent_pid, 123);
            assert_eq!(
                request.working_dir,
                Some(PathBuf::from("working directory"))
            );
            assert_eq!(request.launch_args, arguments[12..]);
        }
        assert_eq!(UPDATE_LAUNCH_MODE.as_str(), UI_VARIANT);
    }

    #[test]
    fn update_helper_requires_explicit_valid_mode_before_the_launch_marker() {
        use soara_platform::system::*;
        let mut arguments: Vec<OsString> = [
            APPLY_UPDATE_ARGUMENT,
            UPDATE_STAGING_ARGUMENT,
            "staged",
            UPDATE_TARGET_ARGUMENT,
            "target",
            UPDATE_PARENT_PID_ARGUMENT,
            "0",
            UPDATE_LAUNCH_ARGUMENTS_MARKER,
            UPDATE_LAUNCH_MODE_ARGUMENT,
            "ratatui",
        ]
        .into_iter()
        .map(OsString::from)
        .collect();
        assert!(parse_update_helper_request(&arguments).is_err());
        arguments.splice(
            7..7,
            [
                OsString::from(UPDATE_LAUNCH_MODE_ARGUMENT),
                OsString::from("unknown"),
            ],
        );
        assert!(parse_update_helper_request(&arguments).is_err());
    }

    #[test]
    fn build_variant_metadata_is_written_without_starting_the_ui() {
        let directory =
            std::env::temp_dir().join(format!("soara-build-variant-test-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        let path = directory.join("variant.txt");
        write_build_variant(path.clone()).unwrap();
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            format!("{UI_VARIANT}\n")
        );
        std::fs::remove_dir_all(directory).unwrap();
    }
}
