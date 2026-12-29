//! Drawing the interface: a blue rail, then pages set like a building-
//! instructions booklet. The Overview numbers each part of the setup as a
//! step; the other pages are titled groups of rows.

use iced::widget::{
    Column, button, column, container, pick_list, progress_bar, row, rule, scrollable, slider,
    space, text, text_editor, text_input, toggler,
};
use iced::widget::{Space, grid};
use iced::{Alignment, Center, Color, Element, Fill, Length, Shrink, Theme};

use super::style::{self, BLACK, EXTRABOLD, SEMIBOLD};
use super::{App, Message, Mode, Page, WineKind};
use crate::config::{Dirs, WineChoice};
use crate::desktop;
use crate::jobs::{Job, mb};
use crate::launcher::Tool;
use crate::mcp::{self, Client};

const CONTENT_WIDTH: f32 = 860.0;

impl App {
    pub fn view(&self) -> Element<'_, Message> {
        match self.mode {
            Mode::Launch(_) => self.splash(),
            Mode::Manager => {
                let title = match self.page {
                    Page::Overview => None,
                    Page::Tools => Some("Tools"),
                    Page::Mcp => Some("MCP servers"),
                    Page::FastFlags => Some("Fast flags"),
                    Page::Settings => Some("Settings"),
                };
                let page = match self.page {
                    Page::Overview => self.overview(),
                    Page::Tools => self.tools(),
                    Page::Mcp => self.mcp(),
                    Page::FastFlags => self.flags_page(),
                    Page::Settings => self.settings(),
                };
                let mut body = Column::new().spacing(20);
                if let Some(title) = title {
                    body = body.push(text(title).size(36).font(BLACK));
                }
                let body = body.push(self.banners()).push(page);
                let content = scrollable(
                    container(body)
                        .padding([32, 32])
                        .max_width(CONTENT_WIDTH)
                        .center_x(Fill),
                )
                .style(style::scroll)
                .height(Fill);
                row![self.sidebar(), content].into()
            }
        }
    }

    fn sidebar(&self) -> Element<'_, Message> {
        let item = |label: &'static str, page: Page| {
            let selected = self.page == page;
            button(
                text(label)
                    .size(15)
                    .font(if selected { EXTRABOLD } else { SEMIBOLD }),
            )
            .width(Fill)
            .padding([9, 14])
            .style(if selected { style::nav_on } else { style::nav })
            .on_press(Message::Navigate(page))
        };
        let (state, light) = if self.studio_running {
            ("Studio is running", style::GREEN)
        } else if self.status.prefix_running {
            ("Wine is running", Color::WHITE)
        } else {
            (
                "Idle",
                Color {
                    a: 0.5,
                    ..Color::WHITE
                },
            )
        };
        let on_rail = |alpha: f32| {
            move |_: &Theme| text::Style {
                color: Some(Color {
                    a: alpha,
                    ..Color::WHITE
                }),
            }
        };
        container(
            column![
                text("Jenever").size(30).font(BLACK).style(on_rail(1.0)),
                text("Roblox Studio on Linux").size(13).style(on_rail(0.94)),
                space().height(28),
                item("Overview", Page::Overview),
                item("Tools", Page::Tools),
                item("MCP", Page::Mcp),
                item("Fast flags", Page::FastFlags),
                item("Settings", Page::Settings),
                space().height(Fill),
                row![
                    container(Space::new())
                        .width(10)
                        .height(10)
                        .style(style::dot(light)),
                    text(state).size(13).font(SEMIBOLD).style(on_rail(1.0)),
                ]
                .spacing(8)
                .align_y(Center),
                text(concat!("v", env!("CARGO_PKG_VERSION")))
                    .size(12)
                    .style(on_rail(0.88)),
            ]
            .spacing(4)
            .padding([28, 16]),
        )
        .width(210)
        .height(Fill)
        .style(style::rail)
        .into()
    }

    /// Progress, errors and notices, shown above every page.
    fn banners(&self) -> Element<'_, Message> {
        let mut col = Column::new().spacing(8);
        if let Some(job) = &self.job {
            col = col.push(self.progress_card(job));
        }
        if let Some(error) = &self.error {
            col = col.push(banner(error, style::error_banner, Message::DismissError));
        }
        if let Some(notice) = &self.notice {
            col = col.push(banner(notice, style::notice, Message::DismissNotice));
        }
        col.into()
    }

    fn progress_card<'a>(&'a self, job: &'a super::RunningJob) -> Element<'a, Message> {
        let bar: Element<'a, Message> = match job.fraction {
            Some(f) => progress_bar(0.0..=1.0, f)
                .girth(8)
                .style(style::progress)
                .into(),
            None => text("Working…").size(12).style(style::muted).into(),
        };
        container(
            column![
                row![
                    text(&job.step).size(17).font(EXTRABOLD).width(Fill),
                    button(text("Cancel").size(13))
                        .style(style::secondary)
                        .on_press(Message::Cancel),
                ]
                .align_y(Center),
                bar,
                text(&job.detail).size(13).style(style::muted),
            ]
            .spacing(8),
        )
        .padding(18)
        .width(Fill)
        .style(style::progress_card)
        .into()
    }

    /// The small window `jenever run` shows while it updates Studio.
    fn splash(&self) -> Element<'_, Message> {
        let body: Element<'_, Message> = match (&self.job, &self.error) {
            (_, Some(error)) => column![
                text("Roblox Studio could not start").size(22).font(BLACK),
                scrollable(text(error).size(13).style(text::danger)).height(Fill),
                row![
                    space().width(Fill),
                    button("Close")
                        .style(style::secondary)
                        .on_press(Message::Cancel),
                ],
            ]
            .spacing(12)
            .into(),
            (Some(job), None) => column![
                text("Roblox Studio").size(26).font(BLACK),
                text(&job.step).size(14).font(EXTRABOLD),
                match job.fraction {
                    Some(f) =>
                        Element::from(progress_bar(0.0..=1.0, f).girth(8).style(style::progress)),
                    None =>
                        Element::from(progress_bar(0.0..=1.0, 0.0).girth(8).style(style::progress)),
                },
                text(&job.detail).size(12).style(style::muted),
                space().height(Fill),
                row![
                    space().width(Fill),
                    button("Cancel")
                        .style(style::secondary)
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

        // The top: what is installed and the one thing to do next.
        let subtitle = match &s.studio {
            Some(v) => format!("{v} · {} channel", self.config.channel),
            None => "Not installed yet".into(),
        };
        let big = |label: &'static str| text(label).size(19).font(BLACK);
        // While a step is open it is the next thing to do, so Launch steps
        // back to grey and the yellow belongs to the step.
        let step_open = !s.webview2 || (self.config.dxvk && s.dxvk.is_none()) || !s.handler;
        let action: Element<'_, Message> = if self.studio_running {
            button(big("Stop"))
                .padding([15, 36])
                .style(style::danger)
                .on_press_maybe((!busy).then_some(Message::Start(Job::StopPrefix)))
                .into()
        } else if ready {
            button(big("Launch"))
                .padding([15, 44])
                .style(if step_open {
                    style::secondary
                } else {
                    style::next
                })
                .on_press_maybe((!busy).then_some(Message::Launch))
                .into()
        } else {
            button(big("Set up"))
                .padding([15, 44])
                .style(style::next)
                .on_press_maybe((!busy).then_some(Message::Start(Job::Prepare {
                    launch: None,
                    register: true,
                })))
                .into()
        };
        let header = row![
            column![
                text("Roblox Studio").size(40).font(BLACK),
                text(subtitle).size(14).style(style::muted),
            ]
            .spacing(4)
            .width(Fill),
            action,
        ]
        .spacing(20)
        .align_y(Center);

        let mut page = column![header].spacing(24);
        if !ready && !busy {
            page = page.push(
                text(
                    "Set up downloads Gin (Wine with Roblox Studio fixes), creates the \
                     prefix, puts Roblox Studio in it, installs WebView2 for signing in \
                     and Microsoft's common fonts, and makes Jenever open roblox-studio: links.",
                )
                .size(14)
                .style(style::muted),
            );
        }

        // The steps, in the order Set up does them.
        let mut steps: Vec<Step<'_>> = Vec::new();

        let (wine_detail, wine_done) = match &s.wine {
            None => ("Checking…".to_owned(), false),
            Some(Ok(path)) => (s.wine_version.clone().unwrap_or_else(|| home(path)), true),
            Some(Err(e)) => (e.clone(), false),
        };
        let mut wine_action = Action {
            label: "Change",
            message: Some(Message::Navigate(Page::Settings)),
        };
        if let (WineChoice::Gin { version }, Some(Ok(Some(latest)))) =
            (&self.config.wine, &self.gin_latest)
            && version.as_deref() != Some(latest.name.as_str())
        {
            wine_action = Action {
                label: if version.is_some() {
                    "Update"
                } else {
                    "Download"
                },
                message: (!busy).then(|| Message::Start(Job::InstallGin(latest.clone()))),
            };
        }
        steps.push(Step {
            title: "Wine",
            detail: wine_detail,
            callout: match &self.config.wine {
                WineChoice::Gin { .. } => "Gin",
                WineChoice::Custom { .. } => "Custom build",
                WineChoice::System => "System Wine",
            },
            done: wine_done,
            optional: false,
            action: Some(wine_action),
        });

        steps.push(Step {
            title: "Prefix",
            detail: home(&self.config.prefix.display().to_string()),
            callout: if s.prefix_ready {
                "Ready"
            } else {
                "Not created"
            },
            done: s.prefix_ready,
            optional: false,
            action: Some(Action {
                label: "Open",
                message: s
                    .prefix_ready
                    .then(|| Message::OpenFolder(self.config.prefix.clone())),
            }),
        });

        steps.push(Step {
            title: "Roblox Studio",
            detail: s.studio.clone().unwrap_or_else(|| "Not installed".into()),
            callout: if s.studio.is_some() {
                "Installed"
            } else {
                "Missing"
            },
            done: s.studio.is_some(),
            optional: false,
            action: Some(Action {
                label: "Update",
                message: (!busy && s.prefix_ready).then_some(Message::Start(Job::UpdateStudio)),
            }),
        });

        steps.push(Step {
            title: "WebView2",
            detail: "Microsoft Edge WebView2, needed to sign in".into(),
            callout: if s.webview2 { "Installed" } else { "Missing" },
            done: s.webview2,
            optional: true,
            action: if s.webview2 {
                None
            } else {
                Some(Action {
                    label: "Install",
                    message: (!busy && s.studio.is_some())
                        .then_some(Message::Start(Job::InstallWebView2)),
                })
            },
        });

        let dxvk_step = match (&s.dxvk, self.config.dxvk) {
            (Some(v), true) => Step {
                title: "DXVK",
                detail: "Direct3D on Vulkan".into(),
                callout: v.as_str(),
                done: true,
                optional: true,
                action: None,
            },
            (None, true) => Step {
                title: "DXVK",
                detail: "Direct3D on Vulkan; not in the prefix yet".into(),
                callout: "Missing",
                done: false,
                optional: true,
                action: Some(Action {
                    label: "Install",
                    message: (!busy && s.prefix_ready).then_some(Message::Start(Job::ApplyDxvk)),
                }),
            },
            (_, false) => Step {
                title: "DXVK",
                detail: "Off: Direct3D goes through Wine's wined3d".into(),
                callout: "Off",
                done: true,
                optional: true,
                action: Some(Action {
                    label: "Settings",
                    message: Some(Message::Navigate(Page::Settings)),
                }),
            },
        };
        steps.push(dxvk_step);

        steps.push(Step {
            title: "Link handler",
            detail: "Opens roblox-studio: and sign-in links with Jenever".into(),
            callout: if s.handler { "Registered" } else { "Not set" },
            done: s.handler,
            optional: true,
            action: if s.handler {
                None
            } else {
                Some(Action {
                    label: "Register",
                    message: (!busy).then_some(Message::Start(Job::RegisterHandler)),
                })
            },
        });

        // With Studio ready, the first step still open leaves the grid and
        // becomes the panel to act on; before that, Set up covers them all.
        let open = ready
            .then(|| steps.iter().position(|step| !step.done && step.optional))
            .flatten();
        let mut cards = Vec::new();
        let mut panel = None;
        for (i, step) in steps.into_iter().enumerate() {
            if Some(i) == open {
                panel = Some(open_step(i + 1, step));
            } else {
                cards.push(step_card(i + 1, step));
            }
        }
        if let Some(panel) = panel {
            page = page.push(panel);
        }
        let rows = cards.len().div_ceil(3) as f32;
        page = page.push(
            grid(cards)
                .columns(3)
                .spacing(12)
                .height(rows * 150.0 + (rows - 1.0) * 12.0),
        );

        let flags_summary = match (self.flags.set.flags.len(), self.flags.set.enabled().count()) {
            (0, _) => "None set; Roblox's defaults".to_owned(),
            (all, on) if all == on => format!("{on} set"),
            (all, on) => format!("{on} on, {} off", all - on),
        };
        page.push(group(
            "Also here",
            vec![
                item(
                    "Fast flags",
                    &flags_summary,
                    Action {
                        label: "Manage",
                        message: Some(Message::Navigate(Page::FastFlags)),
                    }
                    .button(),
                ),
                item(
                    "Microsoft fonts",
                    if s.fonts {
                        "Arial, Times New Roman, Verdana and others are in the prefix"
                    } else {
                        "Arial, Times New Roman, Verdana and others, from Microsoft's own \
                         installers; about 4 MB. Microsoft's licence terms apply"
                    },
                    Action {
                        label: if s.fonts { "Installed" } else { "Install" },
                        message: (!busy && s.prefix_ready && !s.fonts)
                            .then_some(Message::Start(Job::InstallFonts)),
                    }
                    .button(),
                ),
                item(
                    "Studio files",
                    "The current Studio version's folder",
                    Action {
                        label: "Open",
                        message: s.studio_dir.clone().map(Message::OpenFolder),
                    }
                    .button(),
                ),
                item(
                    "Logs",
                    &home(&Dirs::get().logs().display().to_string()),
                    Action {
                        label: "Open",
                        message: Some(Message::OpenFolder(Dirs::get().logs())),
                    }
                    .button(),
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
                        .style(style::secondary)
                        .on_press_maybe(ready.then_some(Message::RunTool(tool)))
                        .into(),
                )
            })
            .collect();

        let mut col = column![].spacing(20);
        if !ready {
            col = col.push(
                text("Set the prefix up on the Overview page to use these tools.")
                    .style(style::muted),
            );
        }
        col.push(group(
            "Run",
            vec![
                item(
                    "Run a program",
                    "Start a .exe or .msi in the prefix",
                    button("Choose…")
                        .style(style::secondary)
                        .on_press_maybe(ready.then_some(Message::RunFile))
                        .into(),
                ),
                item(
                    "Browse drive C:",
                    "Open the prefix's drive_c in the file manager",
                    button("Open")
                        .style(style::secondary)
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
                        .style(style::secondary)
                        .on_press_maybe(ready.then_some(Message::OpenDebugger(false)))
                        .into(),
                ),
                item(
                    "Attach the debugger to Studio",
                    "Pauses Studio in winedbg: `bt all` shows every thread's stack, `cont` \
                     resumes, `detach` lets go",
                    button("Attach")
                        .style(style::secondary)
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
                        .style(style::secondary)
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
                        .style(style::danger)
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
                        .style(style::secondary)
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
            .style(style::muted),
            group(
                "Roblox Studio's server",
                vec![
                    item(
                        "Turn the server on",
                        "In Studio, open the Assistant, then … › Manage MCP Servers, and turn on \
                         \"Enable Studio as MCP server\". A green dot there shows connected \
                         assistants.",
                        button("Roblox docs")
                            .style(style::secondary)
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
            Client::can_add().then(|| {
                column![
                    group(
                        "Add Studio's server to an assistant",
                        self.client_rows(mcp::Server::Studio)
                    ),
                    group(
                        "Add Jenever's server to an assistant",
                        self.client_rows(mcp::Server::Jenever)
                    ),
                ]
                .spacing(20)
            }),
            group(
                if Client::can_add() {
                    "Any other MCP client"
                } else {
                    // The Flatpak cannot reach assistants to add them itself.
                    "Add the servers to an assistant"
                },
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
            .style(style::muted),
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
                    text("Adding…").size(13).style(style::muted).into()
                } else {
                    let add = button(if added { "Add again" } else { "Add" })
                        .style(style::secondary)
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
            pick_list(WineKind::all(), Some(kind), Message::WineKind)
                .style(style::pick)
                .into(),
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
                        .style(style::pick)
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
                            .style(style::secondary)
                            .on_press(Message::CheckGin)
                            .into(),
                    ),
                    Some(Ok(None)) => (
                        "No Gin build has been published yet".into(),
                        button("Check again")
                            .style(style::secondary)
                            .on_press(Message::CheckGin)
                            .into(),
                    ),
                    Some(Ok(Some(r))) => {
                        let have = installed.contains(&r.name);
                        (
                            format!("{} · {}", r.tag, mb(r.size)),
                            if have {
                                badge("Downloaded", true)
                            } else {
                                button("Download")
                                    .style(style::secondary)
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
                                text("Path").size(15).font(SEMIBOLD),
                                text(
                                    "A wine binary, an installed build, a Proton folder, \
                                     or a build tree such as ~/Projects/gin/build"
                                )
                                .size(13)
                                .style(style::muted),
                            ]
                            .spacing(2),
                            row![
                                text_input("/path/to/wine", &self.drafts.custom_wine)
                                    .style(style::input)
                                    .on_input(Message::CustomWineInput)
                                    .on_submit(Message::ApplyCustomWine)
                                    .width(Fill),
                                button("Browse…")
                                    .style(style::secondary)
                                    .on_press(Message::BrowseWine),
                                button("Apply")
                                    .style(style::secondary)
                                    .on_press(Message::ApplyCustomWine),
                            ]
                            .spacing(8),
                        ]
                        .spacing(8),
                    )
                    .padding([14, 0])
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
                    .style(style::secondary)
                    .on_press(Message::AskDelete(false)),
                button("Delete everything")
                    .style(style::danger)
                    .on_press_maybe((!busy).then_some(Message::Start(Job::DeletePrefix))),
            ]
            .spacing(8)
            .into()
        } else {
            button("Delete…")
                .style(style::danger)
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
                                text("Location").size(15).font(SEMIBOLD),
                                text("Changing it starts a new prefix; the old one stays on disk.")
                                    .size(13)
                                    .style(style::muted),
                            ]
                            .spacing(2),
                            row![
                                text_input("/path/to/prefix", &self.drafts.prefix)
.style(style::input)
                                    .on_input(Message::PrefixInput)
                                    .on_submit(Message::ApplyPrefix)
                                    .width(Fill),
                                button("Browse…")
                                    .style(style::secondary)
                                    .on_press(Message::BrowsePrefix),
                                button("Apply")
                                    .style(style::secondary)
                                    .on_press(Message::ApplyPrefix),
                            ]
                            .spacing(8),
                        ]
                        .spacing(8),
                    )
                    .padding([14, 0])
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
.style(style::input)
                                .on_input(Message::ChannelInput)
                                .on_submit(Message::ApplyChannel)
                                .width(180),
                            button("Apply")
                                .style(style::secondary)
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
                            .style(style::secondary)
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
                    "Menu entry and link handler",
                    "Adds Roblox Studio to the app menu and opens \
                     roblox-studio: links with Jenever",
                    if desktop::is_packaged() {
                        badge("From the Flatpak", true)
                    } else if self.status.handler {
                        // Re-registering rewrites the entry, takes Studio's
                        // icon again and makes Jenever the link handler
                        // again, in case something else took it over.
                        row![
                            button("Re-register")
                                .style(style::secondary)
                                .on_press_maybe((!busy).then_some(Message::Start(Job::RegisterHandler))),
                            button("Remove")
                                .style(style::secondary)
                                .on_press_maybe((!busy).then_some(Message::Start(Job::UnregisterHandler))),
                        ]
                        .spacing(8)
                        .into()
                    } else {
                        button("Add")
                            .style(style::secondary)
                            .on_press_maybe((!busy).then_some(Message::Start(Job::RegisterHandler)))
                            .into()
                    },
                )],
            ),
            text(format!("Settings file: {}", Dirs::get().config_file().display()))
                .size(12)
                .style(style::muted),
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
                text("Environment variables").size(15).font(SEMIBOLD),
                text(
                    "One NAME=value a line, for every Wine command in the prefix, such as \
                     WINEDEBUG=+seh,+tid or DXVK_HUD=fps. They win over Jenever's own."
                )
                .size(13)
                .style(style::muted),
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
                .style(style::secondary)
                .on_press(Message::ApplyEnv),
        ]);

        group(
            "Debugging",
            vec![
                container(
                    column![
                        column![
                            text("Launch command").size(15).font(SEMIBOLD),
                            text(
                                "As in Steam: %command% stands for Wine's command line, and \
                                 leading NAME=value words set variables. For example \
                                 strace -f -o /tmp/studio.strace %command%. Empty starts \
                                 Wine directly."
                            )
                            .size(13)
                            .style(style::muted),
                        ]
                        .spacing(2),
                        row![
                            text_input("%command%", &self.drafts.launch_command)
                                .style(style::input)
                                .on_input(Message::LaunchCommandInput)
                                .on_submit(Message::ApplyLaunchCommand)
                                .font(iced::Font::MONOSPACE)
                                .width(Fill),
                            button("Apply")
                                .style(style::secondary)
                                .on_press(Message::ApplyLaunchCommand),
                        ]
                        .spacing(8),
                    ]
                    .spacing(8),
                )
                .padding([14, 0])
                .into(),
                container(env).padding([14, 0]).into(),
            ],
        )
    }
}

/// A titled box of rows with separators between them, like a libadwaita
/// preferences group.
pub(super) fn group<'a>(title: &'a str, rows: Vec<Element<'a, Message>>) -> Element<'a, Message> {
    let mut body = Column::new().width(Fill);
    let count = rows.len();
    for (i, r) in rows.into_iter().enumerate() {
        body = body.push(r);
        if i + 1 < count {
            body = body.push(rule::horizontal(2).style(style::row_rule));
        }
    }
    column![
        text(title).size(19).font(BLACK),
        space().height(8),
        rule::horizontal(3).style(style::section_rule),
        body,
    ]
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
                text(title).size(15).font(SEMIBOLD),
                text(subtitle.to_owned()).size(13).style(style::muted),
            ]
            .spacing(2)
            .width(Fill),
            container(control).width(Shrink),
        ]
        .spacing(16)
        .align_y(Alignment::Center),
    )
    .padding([14, 0])
    .into()
}

/// A state label beside a control, drawn as a parts callout.
pub(super) fn badge<'a>(label: &'a str, ok: bool) -> Element<'a, Message> {
    callout(label, ok)
}

fn banner<'a>(
    message: &'a str,
    look: fn(&Theme) -> container::Style,
    dismiss: Message,
) -> Element<'a, Message> {
    container(
        row![
            text(message).size(14).width(Fill),
            button(text("Dismiss").size(13))
                .style(style::text)
                .on_press(dismiss),
        ]
        .spacing(12)
        .align_y(Center),
    )
    .padding([10, 16])
    .width(Length::Fill)
    .style(look)
    .into()
}

pub(super) fn card(theme: &Theme) -> container::Style {
    style::panel(theme)
}

fn command_row<'a>(title: &'a str, server: mcp::Server) -> Element<'a, Message> {
    let command = mcp::command_line(server);
    item(
        title,
        &command,
        button("Copy")
            .style(style::secondary)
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
                    text("JSON settings").size(15).font(SEMIBOLD),
                    text("For clients that read an mcpServers list, such as Claude Desktop builds or Windsurf")
                        .size(13)
                        .style(style::muted),
                ]
                .spacing(2)
                .width(Fill),
                button("Copy")
                    .style(style::secondary)
                    .on_press(Message::Copy(snippet.clone())),
            ]
            .spacing(16)
            .align_y(Center),
            container(text(snippet).size(13).font(iced::Font::MONOSPACE))
                .padding(12)
                .width(Fill)
                .style(style::well),
        ]
        .spacing(10),
    )
    .padding([14, 0])
    .into()
}

/// One part of the setup, as the Overview numbers it.
struct Step<'a> {
    title: &'a str,
    detail: String,
    /// What the step put in place, or what is missing.
    callout: &'a str,
    done: bool,
    /// Whether Studio runs without it; only these become the open step.
    optional: bool,
    action: Option<Action>,
}

/// A step's button, styled by where it is drawn.
struct Action {
    label: &'static str,
    message: Option<Message>,
}

impl Action {
    fn button<'a>(self) -> Element<'a, Message> {
        self.styled(style::secondary)
    }

    fn styled<'a>(self, look: fn(&Theme, button::Status) -> button::Style) -> Element<'a, Message> {
        button(text(self.label))
            .style(look)
            .on_press_maybe(self.message)
            .into()
    }
}

fn numeral<'a>(
    n: usize,
    size: u32,
    color: fn(&style::Colors) -> iced::Color,
) -> Element<'a, Message> {
    text(n.to_string())
        .size(size)
        .font(BLACK)
        .line_height(0.9)
        .style(move |theme: &Theme| text::Style {
            color: Some(color(style::colors(theme))),
        })
        .into()
}

fn step_card(n: usize, step: Step<'_>) -> Element<'_, Message> {
    let tint: fn(&style::Colors) -> iced::Color = if step.done { |c| c.done } else { |c| c.muted };
    let mut foot = row![callout(step.callout, step.done), space().width(Fill)]
        .spacing(8)
        .align_y(Center);
    if let Some(action) = step.action {
        foot = foot.push(action.button());
    }
    container(
        column![
            row![
                numeral(n, 46, tint),
                text(step.title).size(17).font(BLACK).width(Fill),
            ]
            .spacing(12)
            .align_y(Alignment::End),
            space().height(8),
            text(step.detail).size(13).style(style::muted),
            space().height(Fill),
            foot,
        ]
        .height(Fill),
    )
    .padding(16)
    .width(Fill)
    .height(Fill)
    .style(style::panel)
    .into()
}

/// The step still to do, across the page: its number in yellow, its action
/// in the next-thing colour.
fn open_step(n: usize, step: Step<'_>) -> Element<'_, Message> {
    let mut body = row![
        numeral(n, 64, |c| c.open_numeral),
        column![
            text(step.title).size(22).font(BLACK),
            text(step.detail).size(14).style(style::open_muted),
        ]
        .spacing(4)
        .width(Fill),
    ]
    .spacing(20)
    .align_y(Center);
    if let Some(action) = step.action {
        body = body.push(action.styled(style::open_action));
    }
    container(body)
        .padding([18, 22])
        .width(Fill)
        .style(style::open_step)
        .into()
}

/// A parts callout: a small outlined box.
fn callout(label: &str, ok: bool) -> Element<'_, Message> {
    container(text(label).size(12).font(EXTRABOLD))
        .padding([3, 8])
        .style(style::callout(ok))
        .into()
}

/// Shortens a path under the home folder to `~/…`.
fn home(path: &str) -> String {
    match std::env::var("HOME") {
        Ok(h) if !h.is_empty() && path.starts_with(&h) => format!("~{}", &path[h.len()..]),
        _ => path.to_owned(),
    }
}
