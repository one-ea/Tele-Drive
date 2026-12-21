use std::{collections::BTreeMap, error::Error, ffi::OsString, fmt, sync::LazyLock};

use clap::Command;
use serde_json::{Value, json};

type Catalogue = BTreeMap<String, String>;
static EN: LazyLock<Result<Catalogue, serde_json::Error>> =
    LazyLock::new(|| serde_json::from_str(include_str!("../locales/en.json")));
static ZH: LazyLock<Result<Catalogue, serde_json::Error>> =
    LazyLock::new(|| serde_json::from_str(include_str!("../locales/zh-CN.json")));

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Locale {
    En,
    ZhCn,
}

impl Locale {
    pub fn tag(self) -> &'static str {
        match self {
            Self::En => "en",
            Self::ZhCn => "zh-CN",
        }
    }

    pub fn text(self, key: &str) -> &'static str {
        let selected = match self {
            Self::En => &EN,
            Self::ZhCn => &ZH,
        };
        selected
            .as_ref()
            .ok()
            .and_then(|map| map.get(key))
            .map(String::as_str)
            .or_else(|| {
                EN.as_ref()
                    .ok()
                    .and_then(|map| map.get(key))
                    .map(String::as_str)
            })
            .unwrap_or("[missing translation]")
    }

    pub fn detect(args: &[OsString]) -> Result<Self, MessageError> {
        let system = sys_locale::get_locale();
        let environment = std::env::var("TELE_DRIVE_LANG").ok();
        let mut explicit = None;
        let mut arguments = args.iter().skip(1);
        while let Some(argument) = arguments.next() {
            if argument == "--" {
                break;
            }
            if argument == "--lang" {
                explicit = Some(
                    arguments
                        .next()
                        .and_then(|value| value.to_str())
                        .ok_or_else(|| message("error.language"))?
                        .to_owned(),
                );
            } else if let Some(value) = argument
                .to_str()
                .and_then(|value| value.strip_prefix("--lang="))
            {
                explicit = Some(value.to_owned());
            }
        }
        Self::resolve(
            explicit.as_deref(),
            environment.as_deref(),
            system.as_deref(),
        )
    }

    fn resolve(
        explicit: Option<&str>,
        environment: Option<&str>,
        system: Option<&str>,
    ) -> Result<Self, MessageError> {
        let selected = explicit.or(environment).unwrap_or("auto");
        if selected.eq_ignore_ascii_case("auto") {
            let system = system
                .unwrap_or("en")
                .replace('_', "-")
                .to_ascii_lowercase();
            return Ok(
                if system == "zh"
                    || system.starts_with("zh-cn")
                    || system.starts_with("zh-hans")
                    || system.starts_with("zh-sg")
                {
                    Self::ZhCn
                } else {
                    Self::En
                },
            );
        }
        match selected.replace('_', "-").to_ascii_lowercase().as_str() {
            "zh" | "zh-cn" | "zh-hans" | "zh-sg" => Ok(Self::ZhCn),
            "en" | "en-us" | "en-gb" => Ok(Self::En),
            _ => Err(message("error.language")),
        }
    }

    pub fn command(self, mut command: Command) -> Command {
        command = command.disable_help_subcommand(true);
        command.build();
        let name = command.get_name().to_owned();
        let key = if name == "tele-drive-cli" || name == "tele-drive" {
            "app.about".to_owned()
        } else {
            format!("cmd.{name}")
        };
        if name == "tele-drive-cli"
            || name == "tele-drive"
            || EN
                .as_ref()
                .ok()
                .is_some_and(|map| map.contains_key(key.as_str()))
        {
            command = command.about(self.text(&key)).long_about(self.text(&key));
        }
        command = command
            .disable_help_subcommand(true)
            .subcommand_help_heading(self.text("help.commands").to_owned())
            .help_template(self.text("help.template").to_owned());
        let arguments: Vec<_> = command
            .get_arguments()
            .map(|arg| (arg.get_id().to_string(), arg.is_positional()))
            .collect();
        for (id, positional) in arguments {
            let key = format!("arg.{id}");
            let help = EN
                .as_ref()
                .ok()
                .and_then(|map| map.get(key.as_str()))
                .map(|_| self.text(&key).to_owned());
            let heading = self
                .text(if positional {
                    "help.arguments"
                } else {
                    "help.options"
                })
                .to_owned();
            command = command.mut_arg(id, |arg| {
                let arg = arg.help_heading(heading);
                if let Some(help) = help {
                    arg.help(help.clone()).long_help(help)
                } else {
                    arg
                }
            });
        }
        command = command.mut_arg("help", |arg| {
            arg.help(self.text("arg.help").to_owned())
                .help_heading(self.text("help.options").to_owned())
        });
        if command.get_version().is_some() {
            command = command.mut_arg("version", |arg| {
                arg.help(self.text("arg.version").to_owned())
                    .help_heading(self.text("help.options").to_owned())
            });
        }
        let children: Vec<_> = command
            .get_subcommands()
            .map(|child| child.get_name().to_owned())
            .collect();
        for child in children {
            command = command.mut_subcommand(child, |child| self.command(child));
        }
        command
    }

    pub fn error_json(self, error: &(dyn Error + 'static)) -> Value {
        let key = if let Some(error) = error.downcast_ref::<MessageError>() {
            error.key
        } else if let Some(error) = error.downcast_ref::<tele_drive_core::Error>() {
            use tele_drive_core::Error;
            match error {
                Error::Io(_) => "error.io",
                Error::Database(_) => "error.database",
                Error::Invalid(_) => "error.invalid",
                Error::NotFound(_) => "error.not_found",
                Error::Conflict(_) => "error.conflict",
                Error::SourceChanged => "error.source_changed",
                Error::Integrity(_) => "error.integrity",
                Error::Busy => "error.busy",
                _ => "error.operation",
            }
        } else if error.is::<std::io::Error>() {
            "error.io"
        } else if error.is::<libloading::Error>() {
            "error.native"
        } else {
            "error.operation"
        };
        let mut text = self.text(key).to_owned();
        if let Some(code) = error
            .downcast_ref::<MessageError>()
            .and_then(|error| error.code)
        {
            text = text.replace("{code}", &code.to_string());
        }
        // Original diagnostics may be emitted by OS/native libraries in their
        // own language. Protocol keys and codes stay stable for automation.
        json!({"error": text, "code": key, "details": error.to_string()})
    }
}

#[derive(Debug)]
pub struct MessageError {
    key: &'static str,
    code: Option<i64>,
}
impl MessageError {
    pub fn with_code(mut self, code: i64) -> Self {
        self.code = Some(code);
        self
    }
}
pub fn message(key: &'static str) -> MessageError {
    MessageError { key, code: None }
}
impl fmt::Display for MessageError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let text = Locale::En.text(self.key).to_owned();
        formatter.write_str(&match self.code {
            Some(code) => text.replace("{code}", &code.to_string()),
            None => text,
        })
    }
}
impl Error for MessageError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_and_environment_choices_override_system_and_auto_uses_system()
    -> Result<(), Box<dyn Error>> {
        assert_eq!(
            Locale::resolve(Some("en"), Some("zh-CN"), Some("zh-CN"))?,
            Locale::En
        );
        assert_eq!(
            Locale::resolve(None, Some("zh-CN"), Some("en-US"))?,
            Locale::ZhCn
        );
        assert_eq!(
            Locale::resolve(Some("auto"), Some("en"), Some("zh_CN"))?,
            Locale::ZhCn
        );
        assert_eq!(Locale::resolve(None, None, Some("fr-FR"))?, Locale::En);
        assert_eq!(Locale::resolve(None, None, Some("zh-TW"))?, Locale::En);
        assert!(Locale::resolve(Some("fr"), None, None).is_err());
        Ok(())
    }

    #[test]
    fn catalogues_match_and_preserve_placeholders() -> Result<(), Box<dyn Error>> {
        let english = EN.as_ref().map_err(|error| error.to_string())?;
        let chinese = ZH.as_ref().map_err(|error| error.to_string())?;
        assert_eq!(
            english.keys().collect::<Vec<_>>(),
            chinese.keys().collect::<Vec<_>>()
        );
        fn placeholders(text: &str) -> Vec<&str> {
            let mut result: Vec<_> = text
                .split('{')
                .skip(1)
                .filter_map(|part| part.split_once('}').map(|(key, _)| key))
                .collect();
            result.sort();
            result
        }
        for (key, text) in english {
            let translation = chinese.get(key).ok_or("missing translation")?;
            assert!(!translation.trim().is_empty(), "{key}");
            assert_eq!(placeholders(text), placeholders(translation), "{key}");
        }
        Ok(())
    }
}
