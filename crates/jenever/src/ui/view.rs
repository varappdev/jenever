//! Drawing the interface. Layout follows Bottles: a sidebar, then pages of
//! grouped rows, each with a title, a description and its control.

use iced::widget::{
    Column, button, column, container, pick_list, progress_bar, row, rule, scrollable, slider,
    space, text, text_editor, text_input, toggler,
};
use iced::{Alignment, Border, Center, Element, Fill, Length, Shrink, Theme};

use super::{App, Message, Mode, Page, WineKind};
use crate::config::{Dirs, WineChoice};
use crate::jobs::{Job, mb};
use crate::launcher::Tool;
use crate::mcp;

const CONTENT_WIDTH: f32 = 760.0;

impl App {
    pub fn view(&self) -> Element<'_, Message> {
        match self.mode {
            Mode::Launch(_) => self.splash(),
            Mode::Manager => {
                let page = match self.page {
                    Page::Overview => self.overview(),
                    Page::Tools => self.tools(),
                    Page::Mcp => self.mcp(),
                    Page::FastFlags => self.flags_page(),
                    Page::Settings => self.settings(),
                };
                let body = column![self.banners(), page].spacing(16);
                let content = scrollable(
                    container(body)
                        .padding(24)
                        .max_width(CONTENT_WIDTH)
                        .center_x(Fill),
                )
                .height(Fill);
                row![self.sidebar(), rule::vertical(1), content].into()
            }
        }
    }

    fn sidebar(&self) -> Element<'_, Message> {
        let item = |label: &'static str, page: Page| {
            let selected = self.page == page;
            button(text(label).size(15))
                .width(Fill)
                .padding([8, 12])
                .style(if selected {
                    button::primary
                } else {
                    button::text
                })
                .on_press(Message::Navigate(page))
        };
        let state = if self.studio_running {
            text("Studio is running").size(12).style(text::success)
        } else if self.status.prefix_running {
            text("Wine is running").size(12).style(text::secondary)
        } else {
            text("Idle").size(12).style(text::secondary)
        };
        column![
            text("Jenever").size(22),
            text("Roblox Studio on Linux")
                .size(12)
                .style(text::secondary),
            space().height(16),
            item("Overview", Page::Overview),
            item("Tools", Page::Tools),
            item("MCP", Page::Mcp),
            item("Fast flags", Page::FastFlags),
            item("Settings", Page::Settings),
            space().height(Fill),
            state,
            text(concat!("v", env!("CARGO_PKG_VERSION")))
                .size(12)
                .style(text::secondary),
        ]
        .spacing(4)
        .padding(16)
        .width(210)
        .into()
    }

    /// Progress, errors and notices, shown above every page.
    fn banners(&self) -> Element<'_, Message> {
        let mut col = Column::new().spacing(8);
        if let Some(job) = &self.job {
            col = col.push(self.progress_card(job));
        }
        if let Some(error) = &self.error {
            col = col.push(banner(error, container::danger, Message::DismissError));
        }
        if let Some(notice) = &self.notice {
            col = col.push(banner(notice, container::secondary, Message::DismissNotice));
        }
        col.into()
    }

    fn progress_card<'a>(&'a self, job: &'a super::RunningJob) -> Element<'a, Message> {
        let bar: Element<'a, Message> = match job.fraction {
            Some(f) => progress_bar(0.0..=1.0, f).girth(8).into(),
            None => text("Working…").size(12).style(text::secondary).into(),
        };
        container(
            column![
                row![
                    text(&job.step).size(16).width(Fill),
                    button(text("Cancel").size(13))
                        .style(button::secondary)
                        .on_press(Message::Cancel),
                ]
                .align_y(Center),
                bar,
                text(&job.detail).size(13).style(text::secondary),
            ]
            .spacing(8),
        )
        .padding(16)
        .width(Fill)
        .style(card)
        .into()
    }

    /// The small window `jenever run` shows while it updates Studio.
    fn splash(&self) -> Element<'_, Message> {
        let body: Element<'_, Message> = match (&self.job, &self.error) {
            (_, Some(error)) => column![
                text("Roblox Studio could not start").size(18),
                scrollable(text(error).size(13).style(text::danger)).height(Fill),
                row![
                    space().width(Fill),
                    button("Close")
                        .style(button::secondary)
                        .on_press(Message::Cancel),
                ],
            ]
            .spacing(12)
            .into(),
            (Some(job), None) => column![
                text("Roblox Studio").size(20),
                text(&job.step).size(14),
                match job.fraction {
                    Some(f) => Element::from(progress_bar(0.0..=1.0, f).girth(8)),
                    None => Element::from(progress_bar(0.0..=1.0, 0.0).girth(8)),
                },
                text(&job.detail).size(12).style(text::secondary),
                space().height(Fill),
                row![
                    space().width(Fill),
                    button("Cancel")
                        .style(button::secondary)
                        .on_press(Message::Cancel),
                ],
            ]
            .spacing(10)
            .into(),
            (None, None) => text("Starting…").into(),
        };
        container(body).padding(20).height(Fill).into()
    }

    fn overview(&self) -> Element<'_, Message> {
        let s = &self.status;
        let busy = self.job.is_some();
        let ready = s.prefix_ready && s.studio.is_some();

        // The header: what is installed and the main action.
        let subtitle = match &s.studio {
            Some(v) => format!("{v} · {} channel", self.config.channel),
            None => "Not installed yet".into(),
        };
        let action: Element<'_, Message> = if self.studio_running {
            button(text("Stop").size(16))
                .padding([10, 22])
                .style(button::danger)
                .on_press_maybe((!busy).then_some(Message::Start(Job::StopPrefix)))
                .into()
        } else if ready {
            button(text("Launch").size(16))
                .padding([10, 28])
                .style(button::primary)
                .on_press_maybe((!busy).then_some(Message::Launch))
                .into()
        } else {
            button(text("Set up").size(16))
                .padding([10, 28])
                .style(button::primary)
                .on_press_maybe((!busy).then_some(Message::Start(Job::Prepare {
                    launch: None,
                    register: true,
                })))
                .into()
        };
        let header = container(
            row![
                column![
                    text("Roblox Studio").size(26),
                    text(subtitle).size(14).style(text::secondary),
                ]
                .spacing(4)
                .width(Fill),
                action,
            ]
            .align_y(Center),
        )
        .padding(20)
        .width(Fill)
        .style(card);

        let mut column = column![header].spacing(20);
        if !ready && !busy {
            column = column.push(
                text(
                    "Set up downloads Gin (Wine with Roblox Studio fixes), creates the \
                     prefix, puts Roblox Studio in it, installs WebView2 for signing in, \
                     and makes Jenever open roblox-studio: links.",
                )
                .size(14)
                .style(text::secondary),
            );
        }

        let wine_value = match &s.wine {
            None => "Checking…".to_owned(),
            Some(Ok(path)) => match &s.wine_version {
                Some(v) => format!("{v} · {path}"),
                None => path.clone(),
            },
            Some(Err(e)) => e.clone(),
        };
        let mut wine_row_action = button("Change")
            .style(button::secondary)
            .on_press(Message::Navigate(Page::Settings));
        if let (WineChoice::Gin { version }, Some(Ok(Some(latest)))) =
            (&self.config.wine, &self.gin_latest)
            && version.as_deref() != Some(latest.name.as_str())
        {
            wine_row_action = button(text(if version.is_some() {
                "Update"
            } else {
                "Download"
            }))
            .style(button::primary)
            .on_press_maybe((!busy).then(|| Message::Start(Job::InstallGin(latest.clone()))));
        }

        let studio_action = button("Check for updates")
            .style(button::secondary)
            .on_press_maybe((!busy && s.prefix_ready).then_some(Message::Start(Job::UpdateStudio)));
        let webview_action: Element<'_, Message> = if s.webview2 {
            badge("Installed", true)
        } else {
            button("Install")
                .style(button::secondary)
                .on_press_maybe(
                    (!busy && s.studio.is_some()).then_some(Message::Start(Job::InstallWebView2)),
                )
                .into()
        };
        let (dxvk_value, dxvk_action): (String, Element<'_, Message>) =
            match (&s.dxvk, self.config.dxvk) {
                (Some(v), true) => (
                    format!("Version {v}: Direct3D on Vulkan"),
                    badge("On", true),
                ),
                (None, true) => (
                    "Direct3D on Vulkan; installed during setup".into(),
                    button("Install")
                        .style(button::secondary)
                        .on_press_maybe(
                            (!busy && s.prefix_ready).then_some(Message::Start(Job::ApplyDxvk)),
                        )
                        .into(),
                ),
                (_, false) => (
                    "Off: Direct3D goes through Wine's wined3d".into(),
                    button("Settings")
                        .style(button::secondary)
                        .on_press(Message::Navigate(Page::Settings))
                        .into(),
                ),
            };
        let flags_summary = match (self.flags.set.flags.len(), self.flags.set.enabled().count()) {
            (0, _) => "None set; Roblox's defaults".to_owned(),
            (all, on) if all == on => format!("{on} set"),
            (all, on) => format!("{on} on, {} off", all - on),
        };
        let handler_action: Element<'_, Message> = if s.handler {
            badge("Registered", true)
        } else {
            button("Register")
                .style(button::secondary)
                .on_press_maybe((!busy).then_some(Message::Start(Job::RegisterHandler)))
                .into()
        };

        column
            .push(group(
                "Status",
                vec![
                    item("Wine", &wine_value, wine_row_action.into()),
                    item(
                        "Prefix",
                        &self.config.prefix.display().to_string(),
                        row![
                            badge(
                                if s.prefix_ready {
                                    "Ready"
                                } else {
                                    "Not created"
                                },
                                s.prefix_ready
                            ),
                            button("Open")
                                .style(button::secondary)
                                .on_press(Message::OpenFolder(self.config.prefix.clone())),
                        ]
                        .spacing(8)
                        .align_y(Center)
                        .into(),
                    ),
                    item(
                        "Roblox Studio",
                        s.studio.as_deref().unwrap_or("Not installed"),
                        studio_action.into(),
                    ),
                    item(
                        "WebView2",
                        "Microsoft Edge WebView2, needed to sign in",
                        webview_action,
                    ),
                    item("DXVK", &dxvk_value, dxvk_action),
                    item(
                        "Fast flags",
                        &flags_summary,
                        button("Manage")
                            .style(button::secondary)
                            .on_press(Message::Navigate(Page::FastFlags))
                            .into(),
                    ),
                    item(
                        "Link handler",
                        "Open roblox-studio: and sign-in links with Jenever",
                        handler_action,
                    ),
                ],
            ))
            .push(group(
                "Folders",
                vec![
                    item(
                        "Studio files",
                        "The current Studio version's folder",
                        button("Open")
                            .style(button::secondary)
                            .on_press_maybe(s.studio_dir.clone().map(Message::OpenFolder))
                            .into(),
                    ),
                    item(
                        "Logs",
                        &Dirs::get().logs().display().to_string(),
                        button("Open")
                            .style(button::secondary)
                            .on_press(Message::OpenFolder(Dirs::get().logs()))
                            .into(),
                    ),
                ],
            ))
            .into()
    }

    fn tools(&self) -> Element<'_, Message> {
        let ready = self.status.prefix_ready;
        let busy = self.job.is_some();
        let tool_rows = Tool::ALL
            .iter()
            .map(|&tool| {
                item(
                    tool.name(),
                    tool.description(),
                    button("Open")
                        .style(button::secondary)
                        .on_press_maybe(ready.then_some(Message::RunTool(tool)))
                        .into(),
                )
            })
            .collect();

        let mut col = column![].spacing(20);
        if !ready {
            col = col.push(
                text("Set the prefix up on the Overview page to use these tools.")
                    .style(text::secondary),
            );
        }
        col.push(group(
            "Run",
            vec![
                item(
                    "Run a program",
                    "Start a .exe or .msi in the prefix",
                    button("Choose…")
                        .style(button::primary)
                        .on_press_maybe(ready.then_some(Message::RunFile))
                        .into(),
                ),
                item(
                    "Browse drive C:",
                    "Open the prefix's drive_c in the file manager",
                    button("Open")
                        .style(button::secondary)
                        .on_press(Message::OpenFolder(self.config.prefix.join("drive_c")))
                        .into(),
                ),
            ],
        ))
        .push(group("Wine tools", tool_rows))
        .push(group(
            "Debugging",
            vec![
                item(
                    "Debugger",
                    "winedbg in a Wine console; `info proc` lists processes, `attach <pid>` \
                     debugs one",
                    button("Open")
                        .style(button::secondary)
                        .on_press_maybe(ready.then_some(Message::OpenDebugger(false)))
                        .into(),
                ),
                item(
                    "Attach the debugger to Studio",
                    "Pauses Studio in winedbg: `bt all` shows every thread's stack, `cont` \
                     resumes, `detach` lets go",
                    button("Attach")
                        .style(button::secondary)
                        .on_press_maybe(
                            self.status
                                .prefix_running
                                .then_some(Message::OpenDebugger(true)),
                        )
                        .into(),
                ),
                item(
                    "Logs",
                    "studio.log holds Studio's and Wine's output for the current launch, \
                     studio.prev.log the one before",
                    button("Open")
                        .style(button::secondary)
                        .on_press(Message::OpenFolder(Dirs::get().logs()))
                        .into(),
                ),
            ],
        ))
        .push(group(
            "Processes",
            vec![
                item(
                    "Stop everything",
                    "Kill every Windows program in the prefix, Studio included",
                    button("Stop")
                        .style(button::danger)
                        .on_press_maybe(
                            (!busy && self.status.prefix_running)
                                .then_some(Message::Start(Job::StopPrefix)),
                        )
                        .into(),
                ),
                item(
                    "Repair the prefix",
                    "Stop it, then update it to the current Wine (wineboot --update)",
                    button("Repair")
                        .style(button::secondary)
                        .on_press_maybe(
                            (!busy && ready).then_some(Message::Start(Job::RepairPrefix)),
                        )
                        .into(),
                ),
            ],
        ))
        .into()
    }

    /// The two MCP servers, with buttons that add them to common AI clients.
    fn mcp(&self) -> Element<'_, Message> {
        let s = &self.status;
        let server: Element<'_, Message> = if s.mcp_server {
            badge("Available", true)
        } else if s.studio.is_some() {
            badge("Not in this Studio", false)
        } else {
            badge("Install Studio first", false)
        };

        column![
            text(
                "Jenever offers two MCP servers. Roblox Studio's lets AI assistants read and edit \
                 the places open in Studio, run Luau and playtest. Jenever's own lets them run \
                 Studio under a Wine build and debug it: launch it with WINEDEBUG channels or a \
                 launch command, read the logs, list processes and attach winedbg."
            )
            .size(14)
            .style(text::secondary),
            group(
                "Roblox Studio's server",
                vec![
                    item(
                        "Turn the server on",
                        "In Studio, open the Assistant, then … › Manage MCP Servers, and turn on \
                         \"Enable Studio as MCP server\". A green dot there shows connected \
                         assistants.",
                        button("Roblox docs")
                            .style(button::secondary)
                            .on_press(Message::OpenUrl(
                                "https://create.roblox.com/docs/studio/mcp"
                            ))
                            .into(),
                    ),
                    item(
                        "StudioMCP.exe",
                        "The server, which ships with Studio",
                        server
                    ),
                ],
            ),
            group(
                "Add Studio's server to an assistant",
                self.client_rows(mcp::Server::Studio)
            ),
            group(
                "Add Jenever's server to an assistant",
                self.client_rows(mcp::Server::Jenever)
            ),
            group(
                "Any other MCP client",
                vec![
                    command_row("Studio's server", mcp::Server::Studio),
                    snippet_box(mcp::Server::Studio),
                    command_row("Jenever's server", mcp::Server::Jenever),
                    snippet_box(mcp::Server::Jenever),
                ],
            ),
            text(
                "Assistants with Studio's server see and change what is open in Studio; ones \
                 with Jenever's can start programs in the prefix and change Jenever's settings. \
                 Only add assistants you trust. The commands name this copy of Jenever, so add \
                 them again after moving Jenever. Restart an assistant after adding a server."
            )
            .size(12)
            .style(text::secondary),
        ]
        .spacing(20)
        .into()
    }

    fn client_rows(&self, server: mcp::Server) -> Vec<Element<'_, Message>> {
        self.status
            .mcp_clients
            .iter()
            .map(|c| {
                let added = c.added(server);
                let control: Element<'_, Message> = if self.mcp_adding.contains(&(c.client, server))
                {
                    text("Adding…").size(13).style(text::secondary).into()
                } else {
                    let add = button(if added { "Add again" } else { "Add" })
                        .style(if added {
                            button::secondary
                        } else {
                            button::primary
                        })
                        .on_press_maybe(c.available.then_some(Message::McpAdd(c.client, server)));
                    let mut controls = row![].spacing(8).align_y(Center);
                    if added {
                        controls = controls.push(badge("Added", true));
                    }
                    controls.push(add).into()
                };
                let subtitle = if c.available {
                    c.client.description()
                } else {
                    "Not found on this computer".into()
                };
                item(c.client.name(), &subtitle, control)
            })
            .collect()
    }

    fn settings(&self) -> Element<'_, Message> {
        let busy = self.job.is_some();
        let kind = WineKind::of(&self.config.wine);

        let mut wine_rows = vec![item(
            "Wine build",
            "Gin is Wine with patches for Roblox Studio on Wayland",
            pick_list(WineKind::ALL, Some(kind), Message::WineKind).into(),
        )];
        match &self.config.wine {
            WineChoice::Gin { version } => {
                let installed = &self.status.gin_installed;
                wine_rows.push(item(
                    "Installed version",
                    if installed.is_empty() {
                        "None yet"
                    } else {
                        "Downloaded Gin builds"
                    },
                    pick_list(installed.as_slice(), version.clone(), Message::GinVersion)
                        .placeholder("None")
                        .into(),
                ));
                let (latest_text, latest_action): (String, Element<'_, Message>) = match &self
                    .gin_latest
                {
                    None => ("Checking GitHub…".into(), space().into()),
                    Some(Err(e)) => (
                        e.clone(),
                        button("Retry")
                            .style(button::secondary)
                            .on_press(Message::CheckGin)
                            .into(),
                    ),
                    Some(Ok(None)) => (
                        "No Gin build has been published yet".into(),
                        button("Check again")
                            .style(button::secondary)
                            .on_press(Message::CheckGin)
                            .into(),
                    ),
                    Some(Ok(Some(r))) => {
                        let have = installed.contains(&r.name);
                        (
                            format!("{} · {} · {}", r.tag, mb(r.size), r.name),
                            if have {
                                badge("Downloaded", true)
                            } else {
                                button("Download")
                                    .style(button::primary)
                                    .on_press_maybe(
                                        (!busy).then(|| Message::Start(Job::InstallGin(r.clone()))),
                                    )
                                    .into()
                            },
                        )
                    }
                };
                wine_rows.push(item("Newest release", &latest_text, latest_action));
            }
            WineChoice::Custom { .. } => {
                wine_rows.push(
                    container(
                        column![
                            column![
                                text("Path").size(15),
                                text(
                                    "A wine binary, an installed build, a Proton folder, \
                                     or a build tree such as ~/Projects/gin/build"
                                )
                                .size(13)
                                .style(text::secondary),
                            ]
                            .spacing(2),
                            row![
                                text_input("/path/to/wine", &self.drafts.custom_wine)
                                    .on_input(Message::CustomWineInput)
                                    .on_submit(Message::ApplyCustomWine)
                                    .width(Fill),
                                button("Browse…")
                                    .style(button::secondary)
                                    .on_press(Message::BrowseWine),
                                button("Apply")
                                    .style(button::primary)
                                    .on_press(Message::ApplyCustomWine),
                            ]
                            .spacing(8),
                        ]
                        .spacing(8),
                    )
                    .padding([12, 16])
                    .into(),
                );
            }
            WineChoice::System => {
                wine_rows.push(item(
                    "System Wine",
                    "Uses wine from PATH. Wine without Gin's patches may not run Studio well.",
                    space().into(),
                ));
            }
        }

        let scale_row: Element<'_, Message> = match self.config.scale {
            Some(scale) => item(
                "Scale",
                &format!("{scale:.2}× ({} DPI)", crate::launcher::dpi(scale)),
                slider(1.0..=3.0, scale, Message::Scale)
                    .step(0.25_f32)
                    .width(200)
                    .on_release(Message::ApplyDisplay)
                    .into(),
            ),
            None => space().into(),
        };

        let scale_note = match (self.config.scale, self.status.system_dpi) {
            (Some(_), _) => "Set the prefix's DPI yourself instead of following the desktop".into(),
            (None, Some(dpi)) => format!(
                "Off: the prefix follows the desktop's scale, now {:.2}× ({dpi} DPI)",
                dpi as f32 / 96.0
            ),
            (None, None) => {
                "Off: the desktop's scale is not known, so Wine's default (96 DPI) is used".into()
            }
        };

        let dxvk_version = match (&self.status.dxvk, self.config.dxvk) {
            (Some(v), _) => format!("{v} is in the prefix; Update fetches the newest release"),
            (None, true) => "Not in the prefix yet; Set up or the next launch adds it".into(),
            (None, false) => "Off".into(),
        };

        let gpu = crate::gpu::dedicated();
        let gpu_note = match gpu {
            Some(gpu) => format!(
                "Render Studio on {} instead of the integrated GPU. Faster, but uses \
                 more power; applies the next time Studio starts",
                gpu.name
            ),
            None => {
                "No dedicated GPU was found beside another GPU, so there is nothing to switch to"
                    .into()
            }
        };

        let wayland_note = if std::env::var_os("WAYLAND_DISPLAY").is_some() {
            "Use Wine's Wayland driver, without X11 or XWayland"
        } else {
            "This session has no WAYLAND_DISPLAY; Wayland will not work here"
        };

        let delete: Element<'_, Message> = if self.confirm_delete {
            row![
                button("Cancel")
                    .style(button::secondary)
                    .on_press(Message::AskDelete(false)),
                button("Delete everything")
                    .style(button::danger)
                    .on_press_maybe((!busy).then_some(Message::Start(Job::DeletePrefix))),
            ]
            .spacing(8)
            .into()
        } else {
            button("Delete…")
                .style(button::danger)
                .on_press_maybe(
                    (!busy && self.status.prefix_ready).then_some(Message::AskDelete(true)),
                )
                .into()
        };

        column![
            group("Wine", wine_rows),
            group(
                "Prefix",
                vec![
                    container(
                        column![
                            column![
                                text("Location").size(15),
                                text("Changing it starts a new prefix; the old one stays on disk.")
                                    .size(13)
                                    .style(text::secondary),
                            ]
                            .spacing(2),
                            row![
                                text_input("/path/to/prefix", &self.drafts.prefix)
                                    .on_input(Message::PrefixInput)
                                    .on_submit(Message::ApplyPrefix)
                                    .width(Fill),
                                button("Browse…")
                                    .style(button::secondary)
                                    .on_press(Message::BrowsePrefix),
                                button("Apply")
                                    .style(button::primary)
                                    .on_press(Message::ApplyPrefix),
                            ]
                            .spacing(8),
                        ]
                        .spacing(8),
                    )
                    .padding([12, 16])
                    .into(),
                    item(
                        "Delete the prefix",
                        "Removes Studio, WebView2 and everything else in it",
                        delete,
                    ),
                ],
            ),
            group(
                "Roblox Studio",
                vec![
                    item(
                        "Channel",
                        "The deployment channel; production unless you test betas",
                        row![
                            text_input("production", &self.drafts.channel)
                                .on_input(Message::ChannelInput)
                                .on_submit(Message::ApplyChannel)
                                .width(180),
                            button("Apply")
                                .style(button::secondary)
                                .on_press(Message::ApplyChannel),
                        ]
                        .spacing(8)
                        .into(),
                    ),
                    item(
                        "Update on launch",
                        "Check for a new Studio version every time it starts",
                        toggler(self.config.update_on_launch)
                            .on_toggle(Message::UpdateOnLaunch)
                            .into(),
                    ),
                ],
            ),
            self.debugging_settings(),
            group(
                "Display",
                vec![
                    item(
                        "Wayland",
                        wayland_note,
                        toggler(self.config.wayland)
                            .on_toggle_maybe((!busy).then_some(Message::Wayland))
                            .into(),
                    ),
                    item(
                        "Custom scale",
                        &scale_note,
                        toggler(self.config.scale.is_some())
                            .on_toggle_maybe((!busy).then_some(Message::CustomScale))
                            .into(),
                    ),
                    scale_row,
                    item(
                        "DXVK",
                        "Run Direct3D on Vulkan instead of Wine's wined3d. Usually faster; \
                         turn it off if Studio's viewport is blank or glitches",
                        toggler(self.config.dxvk)
                            .on_toggle_maybe((!busy).then_some(Message::Dxvk))
                            .into(),
                    ),
                    item(
                        "DXVK version",
                        &dxvk_version,
                        button("Update")
                            .style(button::secondary)
                            .on_press_maybe(
                                (!busy && self.config.dxvk && self.status.prefix_ready)
                                    .then_some(Message::Start(Job::UpdateDxvk)),
                            )
                            .into(),
                    ),
                    item(
                        "Use the dedicated GPU",
                        &gpu_note,
                        toggler(self.config.dedicated_gpu && gpu.is_some())
                            .on_toggle_maybe(gpu.is_some().then_some(Message::DedicatedGpu))
                            .into(),
                    ),
                    item(
                        "Match dark mode",
                        match self.system_dark {
                            Some(true) => "The desktop is dark; Wine and Studio follow it when Studio starts",
                            Some(false) => "The desktop is light; Wine and Studio follow it when Studio starts",
                            None => "The desktop's colour scheme is not known, so the prefix is left as it is",
                        },
                        toggler(self.config.match_system_theme)
                            .on_toggle(Message::MatchSystemTheme)
                            .into(),
                    ),
                ],
            ),
            group(
                "Desktop",
                vec![item(
                    "Menu entries and link handler",
                    "Adds Roblox Studio and Jenever to the app menu and opens \
                     roblox-studio: links with Jenever",
                    if self.status.handler {
                        button("Remove")
                            .style(button::secondary)
                            .on_press_maybe((!busy).then_some(Message::Start(Job::UnregisterHandler)))
                            .into()
                    } else {
                        button("Add")
                            .style(button::primary)
                            .on_press_maybe((!busy).then_some(Message::Start(Job::RegisterHandler)))
                            .into()
                    },
                )],
            ),
            text(format!("Settings file: {}", Dirs::get().config_file().display()))
                .size(12)
                .style(text::secondary),
        ]
        .spacing(20)
        .into()
    }
}

impl App {
    /// The launch command and environment variables, for debugging Wine.
    fn debugging_settings(&self) -> Element<'_, Message> {
        let mut env = column![
            column![
                text("Environment variables").size(15),
                text(
                    "One NAME=value a line, for every Wine command in the prefix, such as \
                     WINEDEBUG=+seh,+tid or DXVK_HUD=fps. They win over Jenever's own."
                )
                .size(13)
                .style(text::secondary),
            ]
            .spacing(2),
            text_editor(&self.env_editor)
                .placeholder("WINEDEBUG=+seh,+tid,+timestamp")
                .on_action(Message::EnvAction)
                .font(iced::Font::MONOSPACE)
                .size(13)
                .height(110),
        ]
        .spacing(8);
        if let Some(e) = &self.env_error {
            env = env.push(text(e.clone()).size(13).style(text::danger));
        }
        let env = env.push(row![
            space().width(Fill),
            button("Apply")
                .style(button::primary)
                .on_press(Message::ApplyEnv),
        ]);

        group(
            "Debugging",
            vec![
                container(
                    column![
                        column![
                            text("Launch command").size(15),
                            text(
                                "As in Steam: %command% stands for Wine's command line, and \
                                 leading NAME=value words set variables. For example \
                                 strace -f -o /tmp/studio.strace %command%. Empty starts \
                                 Wine directly."
                            )
                            .size(13)
                            .style(text::secondary),
                        ]
                        .spacing(2),
                        row![
                            text_input("%command%", &self.drafts.launch_command)
                                .on_input(Message::LaunchCommandInput)
                                .on_submit(Message::ApplyLaunchCommand)
                                .font(iced::Font::MONOSPACE)
                                .width(Fill),
                            button("Apply")
                                .style(button::primary)
                                .on_press(Message::ApplyLaunchCommand),
                        ]
                        .spacing(8),
                    ]
                    .spacing(8),
                )
                .padding([12, 16])
                .into(),
                container(env).padding([12, 16]).into(),
            ],
        )
    }
}

/// A titled box of rows with separators between them, like a libadwaita
/// preferences group.
pub(super) fn group<'a>(title: &'a str, rows: Vec<Element<'a, Message>>) -> Element<'a, Message> {
    let mut body = Column::new();
    let count = rows.len();
    for (i, r) in rows.into_iter().enumerate() {
        body = body.push(r);
        if i + 1 < count {
            body = body.push(rule::horizontal(1).style(rule::weak));
        }
    }
    column![
        text(title).size(14).style(text::secondary),
        container(body).width(Fill).style(card),
    ]
    .spacing(8)
    .into()
}

/// A row: a title and a description, and a control on the right.
pub(super) fn item<'a>(
    title: &'a str,
    subtitle: &str,
    control: Element<'a, Message>,
) -> Element<'a, Message> {
    container(
        row![
            column![
                text(title).size(15),
                text(subtitle.to_owned()).size(13).style(text::secondary),
            ]
            .spacing(2)
            .width(Fill),
            container(control).width(Shrink),
        ]
        .spacing(16)
        .align_y(Alignment::Center),
    )
    .padding([12, 16])
    .into()
}

pub(super) fn badge<'a>(label: &'a str, ok: bool) -> Element<'a, Message> {
    container(text(label).size(12))
        .padding([3, 10])
        .style(move |theme: &Theme| {
            if ok {
                container::success(theme)
            } else {
                container::secondary(theme)
            }
            .border(Border::default().rounded(999))
        })
        .into()
}

fn banner<'a>(
    message: &'a str,
    style: fn(&Theme) -> container::Style,
    dismiss: Message,
) -> Element<'a, Message> {
    container(
        row![
            text(message).size(14).width(Fill),
            button(text("Dismiss").size(13))
                .style(button::text)
                .on_press(dismiss),
        ]
        .spacing(12)
        .align_y(Center),
    )
    .padding([10, 16])
    .width(Length::Fill)
    .style(move |theme| style(theme).border(Border::default().rounded(10)))
    .into()
}

pub(super) fn card(theme: &Theme) -> container::Style {
    let palette = theme.extended_palette();
    container::Style::default()
        .background(palette.background.weak.color)
        .border(Border::default().rounded(12))
}

fn command_row<'a>(title: &'a str, server: mcp::Server) -> Element<'a, Message> {
    let command = mcp::command_line(server);
    item(
        title,
        &command,
        button("Copy")
            .style(button::secondary)
            .on_press(Message::Copy(command.clone()))
            .into(),
    )
}

/// An `mcpServers` snippet for a server, for clients without a button.
fn snippet_box<'a>(server: mcp::Server) -> Element<'a, Message> {
    let snippet = mcp::json_snippet(server);
    container(
        column![
            row![
                column![
                    text("JSON settings").size(15),
                    text("For clients that read an mcpServers list, such as Claude Desktop builds or Windsurf")
                        .size(13)
                        .style(text::secondary),
                ]
                .spacing(2)
                .width(Fill),
                button("Copy")
                    .style(button::secondary)
                    .on_press(Message::Copy(snippet.clone())),
            ]
            .spacing(16)
            .align_y(Center),
            container(text(snippet).size(13).font(iced::Font::MONOSPACE))
                .padding(12)
                .width(Fill)
                .style(|theme: &Theme| {
                    container::Style::default()
                        .background(theme.extended_palette().background.base.color)
                        .border(Border::default().rounded(8))
                }),
        ]
        .spacing(10),
    )
    .padding([12, 16])
    .into()
}
