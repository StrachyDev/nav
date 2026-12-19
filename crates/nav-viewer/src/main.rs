// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! `nav-viewer`: a browser window around the Nav engine.

use std::env;
use std::process::ExitCode;

use winit::event_loop::EventLoop;

use nav_viewer::app::{UserEvent, ViewerApp, start_url};
use nav_viewer::{USAGE, flag_from_environment, parse_args};

fn main() -> ExitCode {
    let options = match parse_args(env::args_os().skip(1)) {
        Ok(options) => options,
        Err(error) => {
            eprintln!("nav-viewer: {error}");
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };

    let target = options
        .target
        .as_ref()
        .map(|target| target.to_string_lossy().into_owned());
    let current_dir = env::current_dir().ok();
    let url = match start_url(target.as_deref(), current_dir.as_deref()) {
        Ok(url) => url,
        Err(error) => {
            eprintln!("nav-viewer: {error}");
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };

    let event_loop = match EventLoop::<UserEvent>::with_user_event().build() {
        Ok(event_loop) => event_loop,
        Err(error) => {
            eprintln!("nav-viewer: failed to create event loop: {error}");
            return ExitCode::FAILURE;
        }
    };

    let mut app = ViewerApp::new(
        url,
        event_loop.create_proxy(),
        options.width,
        options.height,
        target.is_none(),
        options.scripts || flag_from_environment("NAV_SCRIPTS"),
        options.script_log || flag_from_environment("NAV_SCRIPT_LOG"),
    );
    if let Err(error) = event_loop.run_app(&mut app) {
        eprintln!("nav-viewer: {error}");
        return ExitCode::FAILURE;
    }

    ExitCode::SUCCESS
}
