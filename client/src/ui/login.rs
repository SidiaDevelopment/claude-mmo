//! Log in or create an account.

use engine::egui::{self, Key, RichText, TextEdit};
use interface::Values;

use super::{theme, window, Action};
use crate::net::Mode;
use crate::text;

const PASSWORD_LENGTH: std::ops::RangeInclusive<usize> = 8..=128;

#[derive(Default)]
pub struct LoginScreen {
    pub username: String,
    password: String,
    repeat: String,
    registering: bool,
    /// Whether one can stay logged in; without that it is not offered.
    pub can_stay: bool,
    /// The player wants to stay logged in.
    pub stay: bool,
    /// Who is logged in on this computer, and needs no password.
    pub known: Option<String>,
    /// The user name gets the keyboard in the next frame.
    focus: bool,
    /// Why the last attempt failed or the last session ended.
    pub message: Option<String>,
}

impl LoginScreen {
    /// `progress`: what is being waited for, if a login is under way.
    pub fn show(&mut self, ctx: &egui::Context, progress: Option<&str>) -> Option<Action> {
        let mut action = None;
        let panel = if self.registering {
            "register"
        } else {
            "login"
        };
        let values = Values::new()
            .flag("login.idle", progress.is_none())
            .flag("login.busy", progress.is_some())
            .text("login.progress", progress.unwrap_or_default());
        let clicked = window::show(ctx, panel, &values, |ui, part| {
            if part.part != "fields" {
                return;
            }
            ui.add_enabled_ui(progress.is_none(), |ui| self.fields(ui));
            if let Some(message) = &self.message {
                ui.add_space(4.0);
                theme::problem(ui, message);
            }
        });
        let enter = progress.is_none() && ctx.input(|i| i.key_pressed(Key::Enter));
        if enter {
            action = self.submit();
        }
        // Both panels have the same script.
        let script: interface::script::Login = window::script(ctx, panel);
        if script.submit.clicked(&clicked) {
            action = self.submit();
        }
        if script.other.clicked(&clicked) {
            self.registering = !self.registering;
            self.message = None;
        }
        if script.cancel.clicked(&clicked) {
            action = Some(Action::Disconnect);
        }
        action
    }

    /// The password is not needed for this user name.
    fn is_known(&self) -> bool {
        let name = self.username.trim();
        let known = self.known.as_ref();
        !self.registering && self.stay && known.is_some_and(|k| k.eq_ignore_ascii_case(name))
    }

    fn fields(&mut self, ui: &mut egui::Ui) {
        let hint = if self.is_known() {
            "Not needed: you are logged in here"
        } else {
            ""
        };
        let field = |ui: &mut egui::Ui, name: &str, value: &mut String, secret: bool| {
            theme::caption(ui, name);
            ui.add(
                TextEdit::singleline(value)
                    .id_salt(name)
                    .password(secret)
                    .hint_text(if secret { hint } else { "" })
                    .desired_width(f32::INFINITY)
                    .margin(egui::Margin::symmetric(10, 8)),
            )
        };
        let first = field(ui, "User name", &mut self.username, false);
        // Ready to type when the program starts.
        let empty = ui.memory(|m| m.focused().is_none()) && self.username.is_empty();
        if std::mem::take(&mut self.focus) || empty {
            first.request_focus();
        }
        field(ui, "Password", &mut self.password, true);
        if self.registering {
            field(ui, "Repeat the password", &mut self.repeat, true);
            let hint = format!(
                "User name: {}. Password: at least 8 characters.",
                text::name_rule()
            );
            ui.label(RichText::new(hint).small().color(theme::MUTED));
        }
        if self.can_stay {
            ui.add_space(4.0);
            ui.checkbox(&mut self.stay, "Stay logged in on this computer");
        }
    }

    fn submit(&mut self) -> Option<Action> {
        if self.is_known() && self.password.is_empty() {
            return Some(Action::LogInAgain);
        }
        self.message = self.mistake();
        self.message.is_none().then(|| Action::LogIn {
            username: self.username.trim().to_owned(),
            password: self.password.clone(),
            mode: if self.registering {
                Mode::Register
            } else {
                Mode::LogIn
            },
            stay: self.can_stay && self.stay,
        })
    }

    /// What can be told without asking the server.
    fn mistake(&self) -> Option<String> {
        let username = self.username.trim();
        let mistake = if username.is_empty() || self.password.is_empty() {
            "Enter your user name and password.".to_owned()
        } else if !self.registering {
            return None;
        } else if !protocol::is_valid_name(username) {
            format!("That user name is not allowed. Use {}.", text::name_rule())
        } else if !PASSWORD_LENGTH.contains(&self.password.len()) {
            "The password must have 8 to 128 characters.".to_owned()
        } else if self.password != self.repeat {
            "The two passwords are different.".to_owned()
        } else {
            return None;
        };
        Some(mistake)
    }

    /// Fills in a saved login.
    pub fn fill(&mut self, username: &str, password: &str) {
        self.registering = false;
        self.username = username.to_owned();
        self.password = password.to_owned();
    }

    /// This player stays logged in, or nobody any more.
    pub fn knows(&mut self, user: Option<&str>) {
        self.known = user.map(str::to_owned);
        if let Some(user) = user {
            self.username = user.to_owned();
            self.stay = true;
        }
    }

    /// The player has logged out and may want to use another account.
    pub fn logged_out(&mut self) {
        self.message = None;
        self.focus = true;
    }

    /// The account exists now: from here on it is a normal login.
    pub fn logged_in(&mut self) {
        self.registering = false;
        self.message = None;
        self.password.clear();
        self.repeat.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mistakes_are_caught_before_asking_the_server() {
        let mut screen = LoginScreen {
            username: "Alice".into(),
            password: "secret".into(),
            ..Default::default()
        };
        assert!(screen.mistake().is_none(), "the server decides on logins");
        screen.registering = true;
        assert!(screen.mistake().unwrap().contains("8 to 128"));
        screen.password = "long enough".into();
        assert!(screen.mistake().unwrap().contains("different"));
        screen.repeat = screen.password.clone();
        assert!(screen.mistake().is_none());
        screen.username = "1 bad".into();
        assert!(screen.mistake().unwrap().contains("not allowed"));
    }

    #[test]
    fn who_stays_logged_in_needs_no_password() {
        let mut screen = LoginScreen {
            can_stay: true,
            ..Default::default()
        };
        screen.knows(Some("Alice"));
        assert_eq!(screen.submit(), Some(Action::LogInAgain));
        // Not for somebody else, or without wanting to stay.
        screen.username = "Bob".into();
        assert_eq!(screen.submit(), None);
        screen.username = "alice ".into();
        assert_eq!(screen.submit(), Some(Action::LogInAgain));
        screen.stay = false;
        assert_eq!(screen.submit(), None);
        assert!(screen.message.is_some());
        // A password that was typed is used.
        screen.stay = true;
        screen.password = "password1".into();
        let sent = screen.submit();
        assert!(matches!(sent, Some(Action::LogIn { stay: true, .. })));
        // After logging out.
        screen.password.clear();
        screen.knows(None);
        assert_eq!(screen.submit(), None);
    }
}
