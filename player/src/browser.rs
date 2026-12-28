use crate::probe::Probe;
use std::{
    path::{Path, PathBuf},
    sync::mpsc::channel,
};
use webrust2_media::{Player, COMPACT, HEADERS, ROOT};
use webview2_com::{
    take_pwstr, wait_with_pump, CoreWebView2EnvironmentOptions,
    CreateCoreWebView2ControllerCompletedHandler, CreateCoreWebView2EnvironmentCompletedHandler,
    DownloadStartingEventHandler, LaunchingExternalUriSchemeEventHandler,
    Microsoft::Web::WebView2::Win32::*, NavigationStartingEventHandler,
    NewWindowRequestedEventHandler, PermissionRequestedEventHandler,
    WebResourceRequestedEventHandler,
};
use windows::{
    core::{w, Interface, Result, BOOL, HSTRING, PCWSTR, PWSTR},
    Win32::{Foundation::*, UI::Shell::SHCreateMemStream},
};

pub struct Options {
    pub player: Player,
    pub standard: bool,
    pub muted: bool,
    pub probe: bool,
    pub report: Option<PathBuf>,
}

pub fn create(hwnd: HWND, path: &Path, standard: bool) -> Result<ICoreWebView2Controller> {
    unsafe {
        let options = CoreWebView2EnvironmentOptions::default();
        options.set_release_channels(COREWEBVIEW2_RELEASE_CHANNELS_STABLE);
        options.set_exclusive_user_data_folder_access(true);
        options.set_are_browser_extensions_enabled(false);
        options.set_enable_tracking_prevention(true);
        let mut flags = "--use-angle=d3d11".to_owned();
        if !standard {
            flags.push(' ');
            flags.push_str(COMPACT);
        }
        options.set_additional_browser_arguments(flags);
        let options: ICoreWebView2EnvironmentOptions = options.into();
        let (tx, rx) = channel();
        let done =
            CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(move |result, env| {
                let _ = tx.send(result.map(|()| env));
                Ok(())
            }));
        CreateCoreWebView2EnvironmentWithOptions(
            PCWSTR::null(),
            &HSTRING::from(path.as_os_str()),
            &options,
            &done,
        )?;
        let env = wait_with_pump(rx)
            .map_err(|_| E_FAIL)??
            .ok_or(E_POINTER)?
            .cast::<ICoreWebView2Environment10>()?;
        let mut raw = PWSTR::null();
        env.UserDataFolder(&mut raw)?;
        if Path::new(&take_pwstr(raw)) != path {
            return Err(E_ACCESSDENIED.into());
        }
        let private = env.CreateCoreWebView2ControllerOptions()?;
        private.SetProfileName(w!("WebRust2Private"))?;
        private.SetIsInPrivateModeEnabled(true)?;
        let (tx, rx) = channel();
        let done = CreateCoreWebView2ControllerCompletedHandler::create(Box::new(
            move |result, controller| {
                let _ = tx.send(result.map(|()| controller));
                Ok(())
            },
        ));
        env.CreateCoreWebView2ControllerWithOptions(hwnd, &private, &done)?;
        Ok(wait_with_pump(rx).map_err(|_| E_FAIL)??.ok_or(E_POINTER)?)
    }
}

pub fn configure(controller: &ICoreWebView2Controller, opts: Options) -> Result<Option<Probe>> {
    unsafe {
        controller.SetIsVisible(false)?;
        let core = controller.CoreWebView2()?.cast::<ICoreWebView2_18>()?;
        let mut private = BOOL::default();
        core.Profile()?.IsInPrivateModeEnabled(&mut private)?;
        if !private.as_bool() {
            return Err(E_ACCESSDENIED.into());
        }
        let settings = core.Settings()?.cast::<ICoreWebView2Settings8>()?;
        settings.SetAreDevToolsEnabled(false)?;
        settings.SetAreHostObjectsAllowed(false)?;
        settings.SetIsWebMessageEnabled(false)?;
        settings.SetAreDefaultScriptDialogsEnabled(false)?;
        settings.SetAreDefaultContextMenusEnabled(false)?;
        settings.SetAreBrowserAcceleratorKeysEnabled(false)?;
        settings.SetIsStatusBarEnabled(false)?;
        settings.SetIsGeneralAutofillEnabled(false)?;
        settings.SetIsPasswordAutosaveEnabled(false)?;
        controller
            .cast::<ICoreWebView2Controller4>()?
            .SetAllowExternalDrop(false)?;
        core.SetIsMuted(opts.muted)?;

        let mut token = 0;
        core.add_PermissionRequested(
            &PermissionRequestedEventHandler::create(Box::new(|_, args| {
                args.ok_or(E_POINTER)?
                    .SetState(COREWEBVIEW2_PERMISSION_STATE_DENY)
            })),
            &mut token,
        )?;
        core.add_NewWindowRequested(
            &NewWindowRequestedEventHandler::create(Box::new(|_, args| {
                args.ok_or(E_POINTER)?.SetHandled(true)
            })),
            &mut token,
        )?;
        core.add_DownloadStarting(
            &DownloadStartingEventHandler::create(Box::new(|_, args| {
                args.ok_or(E_POINTER)?.SetCancel(true)
            })),
            &mut token,
        )?;
        core.add_LaunchingExternalUriScheme(
            &LaunchingExternalUriSchemeEventHandler::create(Box::new(|_, args| {
                args.ok_or(E_POINTER)?.SetCancel(true)
            })),
            &mut token,
        )?;
        let address = opts.player.address();
        core.add_NavigationStarting(
            &NavigationStartingEventHandler::create(Box::new(move |_, args| {
                let args = args.ok_or(E_POINTER)?;
                let mut raw = PWSTR::null();
                let read = args.Uri(&mut raw);
                if take_pwstr(raw) != address || read.is_err() {
                    args.SetCancel(true)?;
                }
                Ok(())
            })),
            &mut token,
        )?;

        let address = opts.player.address();
        let html = opts.player.document();
        core.AddWebResourceRequestedFilter(
            &HSTRING::from(format!("{ROOT}*")),
            COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL,
        )?;
        core.add_WebResourceRequested(
            &WebResourceRequestedEventHandler::create(Box::new(move |sender, args| {
                let args = args.ok_or(E_POINTER)?;
                let request = args.Request()?;
                let env = sender
                    .ok_or(E_POINTER)?
                    .cast::<ICoreWebView2_2>()?
                    .Environment()?;
                let mut uri = PWSTR::null();
                request.Uri(&mut uri)?;
                let requested = take_pwstr(uri);
                let mut method = PWSTR::null();
                request.Method(&mut method)?;
                let method = take_pwstr(method);
                let mut context = COREWEBVIEW2_WEB_RESOURCE_CONTEXT::default();
                args.ResourceContext(&mut context)?;
                let response = if requested == address
                    && method == "GET"
                    && context == COREWEBVIEW2_WEB_RESOURCE_CONTEXT_DOCUMENT
                {
                    let stream = SHCreateMemStream(Some(html.as_bytes())).ok_or(E_OUTOFMEMORY)?;
                    env.CreateWebResourceResponse(&stream, 200, w!("OK"), &HSTRING::from(HEADERS))?
                } else {
                    env.CreateWebResourceResponse(
                        None,
                        404,
                        w!("Not Found"),
                        w!("Content-Length: 0\r\nCache-Control: no-store\r\n"),
                    )?
                };
                args.SetResponse(&response)
            })),
            &mut token,
        )?;
        let probe = if opts.probe {
            Some(Probe::new(&core, &opts.player, opts.report)?)
        } else {
            None
        };
        core.Navigate(&HSTRING::from(opts.player.address()))?;
        Ok(probe)
    }
}
