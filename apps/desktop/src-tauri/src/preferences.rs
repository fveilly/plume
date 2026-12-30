use crate::{
    Desktop, UiResult,
    localization::{Labels, Language},
    menu, message,
};
use narrative_core::Locale;
use narrative_editor::{
    ApiKey, EditorialTurn, LocalPlan, OpenAiPlan, PassageConnection, SubscriptionPlan,
};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::Mutex,
    time::{Duration, Instant},
};
use tauri::{Manager, Theme};

#[derive(Clone, Copy, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum ColorTheme {
    System,
    #[default]
    Light,
    NeutralLight,
    Dark,
    Charcoal,
    Slate,
}

#[derive(Clone, Copy, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
enum StyleKind {
    Theme,
    Snippet,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct LocalStyle {
    kind: StyleKind,
    name: String,
    css: String,
    enabled: bool,
}

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
struct Appearance {
    accent: String,
    interface_font: String,
    text_font: String,
    monospace_font: String,
    quick_font_size: bool,
    theme_file: String,
    styles: Vec<LocalStyle>,
}

impl Appearance {
    fn validate(&self) -> UiResult<()> {
        let accent = self.accent.as_bytes();
        if !accent.is_empty()
            && !(accent.len() == 7
                && accent[0] == b'#'
                && accent[1..].iter().all(u8::is_ascii_hexdigit))
        {
            return Err("The accent must be a six-digit hex color.".into());
        }
        for font in [&self.interface_font, &self.text_font, &self.monospace_font] {
            if font.chars().count() > 80 || font.chars().any(char::is_control) {
                return Err("Check the custom font names.".into());
            }
        }
        let imported_themes = self
            .styles
            .iter()
            .filter(|style| style.enabled && style.kind == StyleKind::Theme)
            .count();
        if (!self.theme_file.is_empty() && !crate::themes::valid_name(&self.theme_file))
            || imported_themes + usize::from(!self.theme_file.is_empty()) > 1
            || self.styles.len() > 16
            || self.styles.iter().enumerate().any(|(index, style)| {
                style.css.len() > 128 * 1024
                    || style.name.trim().is_empty()
                    || style.name.chars().count() > 120
                    || style.name.chars().any(char::is_control)
                    || self.styles[..index]
                        .iter()
                        .any(|other| other.kind == style.kind && other.name == style.name)
            })
        {
            return Err("Check the imported appearance files and active theme.".into());
        }
        Ok(())
    }
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Preferences {
    version: u32,
    theme: ColorTheme,
    language: Language,
    reopen_last_project: bool,
    /// Look for a new version when Plume starts. Empty until the author has answered.
    check_updates: Option<bool>,
    font_size: u8,
    appearance: Appearance,
    indent_width: u8,
    spellcheck: bool,
    autosave_ms: u32,
    diagnostics_enabled: bool,
    diagnostics_delay_ms: u32,
    #[serde(rename = "inspector_open", skip_serializing)]
    _legacy_inspector_open: bool,
    sync_preview_scroll: bool,
    show_line_numbers: bool,
    show_format_toolbar: bool,
    focus_show_workspaces: bool,
    focus_show_chapters: bool,
    focus_show_modes: bool,
    focus_show_status: bool,
    focus_show_line_numbers: bool,
    focus_show_format_toolbar: bool,
    /// Ask before running the action the assistant read from a message.
    confirm_assistant_actions: bool,
    /// Let the model consult the book with read-only tools when it revises,
    /// reviews or answers about a passage.
    book_research: bool,
    ai: AiPreferences,
    translation_languages: TranslationLanguages,
}

/// Saved as `mock`, `openai`, `chatgpt`, or `local` for the first local server,
/// then `local-2`, `local-3` and so on.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(try_from = "String", into = "String")]
pub enum AiProvider {
    Mock,
    Local(u8),
    Openai,
    Chatgpt,
}

impl From<AiProvider> for String {
    fn from(provider: AiProvider) -> Self {
        match provider {
            AiProvider::Mock => "mock".into(),
            AiProvider::Local(1) => "local".into(),
            AiProvider::Local(number) => format!("local-{number}"),
            AiProvider::Openai => "openai".into(),
            AiProvider::Chatgpt => "chatgpt".into(),
        }
    }
}

impl TryFrom<String> for AiProvider {
    type Error = &'static str;

    fn try_from(id: String) -> Result<Self, Self::Error> {
        let provider = match id.as_str() {
            "mock" => Self::Mock,
            "local" => Self::Local(1),
            "openai" => Self::Openai,
            "chatgpt" => Self::Chatgpt,
            _ => id
                .strip_prefix("local-")
                .and_then(|number| number.parse().ok())
                .filter(|number| *number > 1)
                .map(Self::Local)
                .ok_or("Choose an AI connection.")?,
        };
        // One server has one spelling, because it also names the folder of its key.
        (String::from(provider) == id)
            .then_some(provider)
            .ok_or("Choose an AI connection.")
    }
}

impl AiProvider {
    pub fn is_local(self) -> bool {
        matches!(self, Self::Local(_))
    }

    /// The subscription provider behind a plan connection.
    fn plan_provider(self) -> Option<&'static str> {
        match self {
            Self::Chatgpt => Some("openai"),
            Self::Mock | Self::Local(_) | Self::Openai => None,
        }
    }
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct AiPreferences {
    enabled: bool,
    provider: Option<AiProvider>,
    model: String,
    endpoint: String,
    context_window: Option<usize>,
    output_limit: Option<usize>,
    /// Global effort saved before per-task preferences were introduced.
    #[serde(skip_serializing_if = "Option::is_none")]
    effort: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    efforts: Option<PerTask>,
    /// Models chosen for individual tasks. An empty entry uses `model`.
    #[serde(skip_serializing_if = "Option::is_none")]
    models: Option<PerTask>,
    /// The connection of each task that does not use `provider`.
    #[serde(skip_serializing_if = "Option::is_none")]
    connections: Option<TaskConnections>,
    /// The sources the author added, also those that no task uses. Absent from older settings.
    #[serde(skip_serializing_if = "Option::is_none")]
    sources: Option<Vec<AiProvider>>,
    /// What the author entered for sources that do not report it themselves.
    #[serde(skip_serializing_if = "Option::is_none")]
    entered: Option<EnteredSources>,
    /// The local servers. Older settings have one, in `endpoint` and `entered`.
    #[serde(skip_serializing_if = "Option::is_none")]
    servers: Option<Vec<LocalServer>>,
    /// Set for a trial run, which must use exactly the requested model.
    #[serde(skip)]
    exact_model: bool,
    /// The installation-local plan account directory, set when loaded.
    #[serde(skip)]
    account_root: Option<PathBuf>,
    /// The local server API key from the installation-local store, set when loaded.
    #[serde(skip)]
    local_key: Option<ApiKey>,
    /// The interface language, for messages from the local server check.
    #[serde(skip)]
    language: Language,
}

/// A server on this computer. It has its own API key in the installation-local store.
#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct LocalServer {
    id: AiProvider,
    /// Empty for the usual name.
    #[serde(default)]
    name: String,
    endpoint: String,
    #[serde(default)]
    models: Vec<String>,
    #[serde(default)]
    context_window: Option<usize>,
    #[serde(default)]
    output_limit: Option<usize>,
}

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
struct EnteredSources {
    local: Option<EnteredSource>,
    openai: Option<EnteredSource>,
}

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
struct EnteredSource {
    /// Only lists the models in the settings. Each task names its own.
    models: Vec<String>,
    context_window: Option<usize>,
    output_limit: Option<usize>,
}

/// One optional value for each assisted-writing task.
#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
struct PerTask {
    rewrite: Option<String>,
    review: Option<String>,
    question: Option<String>,
    page: Option<String>,
}

impl PerTask {
    fn every(value: Option<String>) -> Self {
        Self {
            rewrite: value.clone(),
            review: value.clone(),
            question: value,
            page: None,
        }
    }

    fn slot(&mut self, task: AiTask) -> &mut Option<String> {
        match task {
            AiTask::Rewrite => &mut self.rewrite,
            AiTask::Review => &mut self.review,
            AiTask::Question => &mut self.question,
            AiTask::Page => &mut self.page,
        }
    }

    /// The non-empty value chosen for `task`.
    fn get(&self, task: AiTask) -> Option<&str> {
        match task {
            AiTask::Rewrite => &self.rewrite,
            AiTask::Review => &self.review,
            AiTask::Question => &self.question,
            AiTask::Page => &self.page,
        }
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    }
}

/// The connections that single tasks use instead of the main one.
#[derive(Clone, Copy, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
struct TaskConnections {
    rewrite: Option<AiProvider>,
    review: Option<AiProvider>,
    question: Option<AiProvider>,
    page: Option<AiProvider>,
}

impl TaskConnections {
    fn get(self, task: AiTask) -> Option<AiProvider> {
        match task {
            AiTask::Rewrite => self.rewrite,
            AiTask::Review => self.review,
            AiTask::Question => self.question,
            // The text of a page is written like an answer until the author chooses otherwise.
            AiTask::Page => self.page.or(self.question),
        }
    }
}

/// A model and effort the author compares with others on the same request.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Candidate {
    /// The connection to run on; the saved connection when absent.
    #[serde(default)]
    connection: Option<AiProvider>,
    model: String,
    effort: Option<String>,
}

/// The context window a plan model gets when its catalog reports none, and
/// the output limit for plan runs, as Settings fill them in.
const PLAN_CONTEXT_WINDOW: usize = 128_000;
const PLAN_OUTPUT_LIMIT: usize = 8_192;

#[derive(Clone, Copy, PartialEq)]
pub enum AiTask {
    Rewrite,
    Review,
    Question,
    /// The text of a page of the story bible, but not the notes it is written from.
    Page,
}

impl AiTask {
    const ALL: [Self; 4] = [Self::Rewrite, Self::Review, Self::Question, Self::Page];
}

impl From<&EditorialTurn> for AiTask {
    fn from(turn: &EditorialTurn) -> Self {
        match turn {
            EditorialTurn::Ask { .. } | EditorialTurn::Interpret { .. } => Self::Question,
            EditorialTurn::DraftCreation { .. } | EditorialTurn::Opinion { .. } => Self::Rewrite,
            EditorialTurn::Evaluate { .. }
            | EditorialTurn::Discuss { .. }
            | EditorialTurn::CheckDraft { .. }
            | EditorialTurn::CheckScene { .. } => Self::Review,
        }
    }
}

impl Default for AiPreferences {
    fn default() -> Self {
        Self {
            enabled: false,
            provider: None,
            model: String::new(),
            endpoint: "http://127.0.0.1:8080".into(),
            context_window: None,
            output_limit: Some(1024),
            effort: None,
            efforts: None,
            models: None,
            connections: None,
            sources: None,
            entered: None,
            servers: None,
            exact_model: false,
            account_root: None,
            local_key: None,
            language: Language::default(),
        }
    }
}

impl AiPreferences {
    fn enabled(&self) -> bool {
        self.enabled
    }

    /// The model for `task`: the author's choice for it, otherwise the
    /// connection's model.
    fn task_model(&self, task: Option<AiTask>) -> &str {
        task.and_then(|task| self.own_model(task))
            .unwrap_or_else(|| self.model.trim())
    }

    /// The model chosen for `task`. A page without one uses that of the questions, unless it runs
    /// on another connection, where that model means nothing.
    fn own_model(&self, task: AiTask) -> Option<&str> {
        let models = self.models.as_ref()?;
        let is_like_question = task == AiTask::Page
            && self.own_connection(task) == self.own_connection(AiTask::Question);
        models.get(task).or_else(|| {
            is_like_question
                .then(|| models.get(AiTask::Question))
                .flatten()
        })
    }

    fn limits(&self, task: Option<AiTask>) -> UiResult<(String, usize, usize)> {
        let model = self.task_model(task).to_owned();
        let context_window = self
            .context_window
            .ok_or("Enter the model context window.")?;
        let max_output_tokens = self.output_limit.ok_or("Enter the output token limit.")?;
        Ok((model, context_window, max_output_tokens))
    }

    /// The reasoning effort the author chose for `task`, for every connection
    /// that accepts one. `None` keeps the model's or server's default.
    fn task_effort(&self, task: AiTask) -> Option<String> {
        match &self.efforts {
            Some(efforts) => efforts.get(task).or_else(|| {
                (task == AiTask::Page)
                    .then(|| efforts.get(AiTask::Question))
                    .flatten()
            }),
            None => self.effort.as_deref().filter(|effort| !effort.is_empty()),
        }
        .map(str::to_owned)
    }

    /// The effort the author chose for the text of a page.
    pub fn page_effort(&self) -> Option<String> {
        let efforts = self.efforts.as_ref()?;
        efforts.get(AiTask::Page).map(str::to_owned)
    }

    fn server(&self, provider: AiProvider) -> Option<&LocalServer> {
        let mut servers = self.servers.iter().flatten();
        servers.find(|server| server.id == provider)
    }

    /// The address of the local server this run uses. A server that is not
    /// saved has none, so nothing is sent to another one.
    fn local_endpoint(&self) -> &str {
        let server = self.provider.and_then(|provider| self.server(provider));
        match (server, self.provider) {
            (Some(server), _) => server.endpoint.trim(),
            (None, Some(AiProvider::Local(1)) | None) => self.endpoint.trim(),
            (None, Some(_)) => "",
        }
    }

    fn server_at(&self, endpoint: &str) -> Option<AiProvider> {
        let is_same = |other: &str| {
            other.trim().trim_end_matches('/') == endpoint.trim().trim_end_matches('/')
        };
        match &self.servers {
            Some(servers) => servers
                .iter()
                .find(|server| is_same(&server.endpoint))
                .map(|server| server.id),
            None => is_same(&self.endpoint).then_some(AiProvider::Local(1)),
        }
    }

    /// The local servers the author added.
    fn local_servers(&self) -> impl Iterator<Item = AiProvider> {
        let added = self.sources.iter().flatten().copied();
        added.filter(|provider| provider.is_local())
    }

    /// The connection the author chose for `task`, when it is not the main one.
    fn own_connection(&self, task: AiTask) -> Option<AiProvider> {
        self.connections
            .and_then(|connections| connections.get(task))
            .filter(|provider| Some(*provider) != self.provider)
    }

    /// Moves this one run to the connection the author chose for `task`.
    /// `prepare_connection` then completes it.
    fn follow_task(&mut self, task: AiTask) -> UiResult<()> {
        let Some(provider) = self.own_connection(task) else {
            return Ok(());
        };
        let model = self.own_model(task).unwrap_or_default().to_owned();
        // The local server runs what it has loaded. A plan has to be told.
        if model.is_empty() && !provider.is_local() {
            return Err("Choose a model for each task that uses another connection.".into());
        }
        self.move_to(provider)?;
        // The other models mean nothing here.
        self.model = model;
        self.models = None;
        Ok(())
    }

    /// Changes the connection of this one run. A plan takes the window its
    /// catalog reports, and a local server that of its loaded model, unless the
    /// author entered one. The metered API needs the limits the author entered.
    fn move_to(&mut self, provider: AiProvider) -> UiResult<()> {
        let entered = self.entered.as_ref().and_then(|entered| match provider {
            AiProvider::Local(1) => entered.local.as_ref(),
            AiProvider::Openai => entered.openai.as_ref(),
            AiProvider::Local(_) | AiProvider::Chatgpt | AiProvider::Mock => None,
        });
        let limits = match self.server(provider) {
            Some(server) => Some((server.context_window, server.output_limit)),
            None => entered.map(|source| (source.context_window, source.output_limit)),
        };
        (self.context_window, self.output_limit) = match (provider, limits) {
            (AiProvider::Local(_), limits) => limits.unwrap_or_default(),
            (AiProvider::Chatgpt, _) => (None, Some(PLAN_OUTPUT_LIMIT)),
            (AiProvider::Openai, Some(limits @ (Some(_), Some(_)))) => limits,
            (AiProvider::Openai | AiProvider::Mock, _) => {
                return Err(self
                    .language
                    .labels()
                    .get("model-trial-connection-unavailable")
                    .into());
            }
        };
        self.provider = Some(provider);
        self.connections = None;
        // The key of one server is never sent to another.
        self.local_key = None;
        Ok(())
    }

    /// Runs `task` with a trial candidate in place of the saved choice. A
    /// candidate on another connection moves this one run to it.
    fn try_candidate(&mut self, task: AiTask, candidate: Candidate) -> UiResult<()> {
        let model = candidate.model.trim();
        if model.is_empty() {
            return Err("Choose a model for every configuration.".into());
        }
        if let Some(provider) = candidate
            .connection
            .filter(|provider| Some(*provider) != self.provider)
        {
            self.move_to(provider)?;
        }
        let legacy = self.effort.clone().filter(|effort| !effort.is_empty());
        *self
            .efforts
            .get_or_insert_with(|| PerTask::every(legacy))
            .slot(task) = candidate.effort.filter(|effort| !effort.is_empty());
        *self.models.get_or_insert_with(PerTask::default).slot(task) = Some(model.to_owned());
        self.exact_model = true;
        Ok(())
    }

    /// Moves a run to the connection of its task or of its trial candidate, and
    /// completes it: the local server's key, or the plan model's context window.
    pub async fn choose_connection(
        &mut self,
        app: &tauri::AppHandle,
        task: Option<AiTask>,
        candidate: Option<Candidate>,
    ) -> UiResult<()> {
        if let Some(task) = task {
            if candidate
                .as_ref()
                .is_none_or(|candidate| candidate.connection.is_none())
            {
                self.follow_task(task)?;
            }
            if let Some(candidate) = candidate {
                self.try_candidate(task, candidate)?;
            }
            self.prepare_connection(app, Some(task)).await?;
        }
        self.resolve_local(task).await
    }

    /// Completes a run that moved to another connection.
    async fn prepare_connection(
        &mut self,
        app: &tauri::AppHandle,
        task: Option<AiTask>,
    ) -> UiResult<()> {
        match self.provider {
            Some(server @ AiProvider::Local(_)) if self.local_key.is_none() => {
                self.local_key = crate::local_key::load(app, server)?;
            }
            Some(provider @ AiProvider::Chatgpt) if self.context_window.is_none() => {
                // Previewing every page asks this many times in a row.
                static KNOWN: Mutex<Option<(Instant, String, usize)>> = Mutex::new(None);
                let wanted = self.task_model(task);
                let known = KNOWN.lock().map_err(message)?.clone();
                let window = match known {
                    Some((since, model, window))
                        if model == wanted && since.elapsed() < Duration::from_secs(600) =>
                    {
                        window
                    }
                    _ => {
                        let plan = provider.plan_provider().unwrap_or_default();
                        let models =
                            crate::subscription::plan_models(app.clone(), plan.into()).await?;
                        let window = models
                            .iter()
                            .find(|model| model.slug == wanted)
                            .and_then(|model| model.context_window)
                            .unwrap_or(PLAN_CONTEXT_WINDOW);
                        *KNOWN.lock().map_err(message)? =
                            Some((Instant::now(), wanted.to_owned(), window));
                        window
                    }
                };
                self.context_window = Some(window);
            }
            _ => {}
        }
        Ok(())
    }

    fn subscription_plan(&self, provider: &str, task: AiTask) -> UiResult<SubscriptionPlan> {
        let (model, context_window, max_output_tokens) = self.limits(Some(task))?;
        let plan = SubscriptionPlan {
            provider: provider.into(),
            model,
            context_window,
            max_output_tokens,
            effort: self.task_effort(task),
            account_root: self.account_root.clone().unwrap_or_default(),
        };
        plan.validate().map_err(message)?;
        Ok(plan)
    }

    /// A local connection without a context window follows the server: each
    /// run takes the model and window from `GET /v1/models`.
    fn follows_server(&self) -> bool {
        self.provider.is_some_and(AiProvider::is_local) && self.context_window.is_none()
    }

    /// Picks the local model for this run from the models the server has
    /// loaded: the author's choice for `task` when it is listed, then the
    /// connection's model, otherwise the first. A trial run accepts only
    /// its requested model. The server's context window replaces the saved
    /// one. A server without a model list keeps a complete saved configuration.
    async fn resolve_local(&mut self, task: Option<AiTask>) -> UiResult<()> {
        if !self.provider.is_some_and(AiProvider::is_local) {
            return Ok(());
        }
        let models = match narrative_editor::list_local_models(
            self.local_endpoint(),
            self.local_key.as_ref(),
        )
        .await
        {
            Ok(models) => models,
            Err(_) if !self.follows_server() && !self.task_model(task).is_empty() => {
                return Ok(());
            }
            Err(error) => return Err(message(error)),
        };
        let wanted = self.task_model(task);
        let requested = models.iter().find(|model| model.id == wanted);
        if requested.is_none() && self.exact_model {
            return Err(format!(
                "{wanted} {}",
                self.language.labels().get("model-trial-model-unloaded")
            ));
        }
        let Some(choice) = requested
            .or_else(|| models.iter().find(|model| model.id == self.model.trim()))
            .or(models.first())
        else {
            return Err(self.language.labels().get("local-no-model").into());
        };
        // These preferences serve one request, so the resolved model now
        // stands for every task.
        self.model = choice.id.clone();
        self.models = None;
        if let Some(window) = choice.context_window {
            self.context_window = Some(window);
        }
        let window = self
            .context_window
            .ok_or_else(|| self.language.labels().get("local-no-context").to_owned())?;
        if self.output_limit.is_none() {
            self.output_limit = Some(narrative_editor::default_output_tokens(window));
        }
        Ok(())
    }

    fn validate(&self) -> UiResult<()> {
        for (index, server) in self.servers.iter().flatten().enumerate() {
            let earlier = self.servers.iter().flatten().take(index);
            if !server.id.is_local()
                || server.name.chars().count() > 60
                || server.name.chars().any(char::is_control)
                || earlier.into_iter().any(|other| other.id == server.id)
            {
                return Err("Check the names of the local servers.".into());
            }
            narrative_editor::validate_local_endpoint(server.endpoint.trim()).map_err(message)?;
        }
        for task in AiTask::ALL {
            if let Some(provider) = self.own_connection(task) {
                let mut own = self.clone();
                own.follow_task(task)?;
                if provider.plan_provider().is_some() {
                    own.context_window = Some(PLAN_CONTEXT_WINDOW);
                }
                own.validate()?;
            }
        }
        if self.follows_server() {
            return narrative_editor::validate_local_endpoint(self.local_endpoint())
                .map_err(message);
        }
        for task in AiTask::ALL {
            if self.own_connection(task).is_some() {
                continue;
            }
            match self.provider.and_then(AiProvider::plan_provider) {
                Some(provider) => self.subscription_plan(provider, task).map(|_| ())?,
                None => self.plans_for(Some(task)).map(|_| ())?,
            }
        }
        Ok(())
    }

    /// Plans for saved workflows, which use the server's or model's default effort.
    pub fn plans(&self) -> UiResult<(Option<OpenAiPlan>, Option<LocalPlan>)> {
        self.plans_for(None)
    }

    fn plans_for(&self, task: Option<AiTask>) -> UiResult<(Option<OpenAiPlan>, Option<LocalPlan>)> {
        let effort = task.and_then(|task| self.task_effort(task));
        let provider = self.provider.ok_or("Choose an AI connection.")?;
        match provider {
            AiProvider::Mock => return Ok((None, None)),
            AiProvider::Chatgpt => {
                return Err("Saved review workflows do not use subscription plans yet. Use the writing assistant, or choose another connection for this workflow.".into());
            }
            AiProvider::Local(_) | AiProvider::Openai => {}
        }
        let (model, context_window, max_output_tokens) = self.limits(task)?;
        if provider.is_local() {
            let plan = LocalPlan {
                endpoint: self.local_endpoint().to_owned(),
                model,
                context_window,
                max_output_tokens,
                api_key: self.local_key.clone(),
                effort,
            };
            plan.validate().map_err(message)?;
            Ok((None, Some(plan)))
        } else {
            let plan = OpenAiPlan {
                model,
                context_window,
                max_output_tokens,
                effort,
            };
            plan.validate().map_err(message)?;
            Ok((Some(plan), None))
        }
    }

    pub fn passage_connection(&self, task: AiTask) -> UiResult<PassageConnection> {
        if let Some(provider) = self.provider.and_then(AiProvider::plan_provider) {
            let plan = self.subscription_plan(provider, task)?;
            if self.account_root.is_none() {
                return Err("The plan account location is unavailable.".into());
            }
            return Ok(PassageConnection::Subscription(plan));
        }
        let (openai, local) = self.plans_for(Some(task))?;
        Ok(match (openai, local) {
            (Some(plan), _) => PassageConnection::OpenAi(plan),
            (_, Some(plan)) => PassageConnection::Local(plan),
            _ => PassageConnection::Simulation,
        })
    }
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct TranslationLanguages {
    preferred: Option<Locale>,
    usage: Vec<TargetLanguageUsage>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
struct TargetLanguageUsage {
    language: Locale,
    openings: u32,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LanguageChoice {
    Prefer,
    Unprefer,
    Opened,
}

impl TranslationLanguages {
    fn update(&mut self, language: Locale, choice: LanguageChoice) {
        match choice {
            LanguageChoice::Prefer => self.preferred = Some(language),
            LanguageChoice::Unprefer => {
                if self.preferred.as_ref() == Some(&language) {
                    self.preferred = None;
                }
            }
            LanguageChoice::Opened => {
                let openings = self
                    .usage
                    .iter()
                    .position(|entry| entry.language == language)
                    .map_or(1, |index| {
                        self.usage.remove(index).openings.saturating_add(1)
                    });
                self.usage
                    .insert(0, TargetLanguageUsage { language, openings });
            }
        }
    }
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            version: 1,
            theme: ColorTheme::Light,
            language: Language::System,
            reopen_last_project: false,
            check_updates: None,
            font_size: 17,
            appearance: Appearance::default(),
            indent_width: 4,
            spellcheck: true,
            autosave_ms: 750,
            diagnostics_enabled: true,
            diagnostics_delay_ms: 750,
            _legacy_inspector_open: false,
            sync_preview_scroll: true,
            show_line_numbers: false,
            show_format_toolbar: false,
            focus_show_workspaces: false,
            focus_show_chapters: false,
            focus_show_modes: true,
            focus_show_status: true,
            focus_show_line_numbers: true,
            focus_show_format_toolbar: true,
            confirm_assistant_actions: false,
            book_research: true,
            ai: AiPreferences::default(),
            translation_languages: TranslationLanguages::default(),
        }
    }
}

impl Preferences {
    fn validate(&self) -> UiResult<()> {
        if self.version != 1 {
            return Err("This settings file was written by a different version of Plume.".into());
        }
        if !(12..=32).contains(&self.font_size)
            || !(2..=8).contains(&self.indent_width)
            || !(250..=5_000).contains(&self.autosave_ms)
            || !(250..=5_000).contains(&self.diagnostics_delay_ms)
        {
            return Err("Check the editor font size, indentation, and autosave delay.".into());
        }
        self.appearance.validate()?;
        if self.ai.enabled() {
            self.ai.validate()?;
        }
        Ok(())
    }

    fn read(path: &Path) -> UiResult<Self> {
        match fs::read(path) {
            Ok(bytes) => {
                let settings: Self = serde_json::from_slice(&bytes).map_err(message)?;
                settings.validate()?;
                Ok(settings)
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(message(error)),
        }
    }

    fn apply_theme(&self, window: &tauri::WebviewWindow) {
        let custom = !self.appearance.theme_file.is_empty()
            || self
                .appearance
                .styles
                .iter()
                .any(|style| style.enabled && style.kind == StyleKind::Theme);
        let theme = match (self.theme, custom) {
            (ColorTheme::System, _) | (_, true) => None,
            (ColorTheme::Light | ColorTheme::NeutralLight, false) => Some(Theme::Light),
            (ColorTheme::Dark | ColorTheme::Charcoal | ColorTheme::Slate, false) => {
                Some(Theme::Dark)
            }
        };
        // The menus first: a window that follows Windows reads the color from there.
        #[cfg(windows)]
        let _ = window.run_on_main_thread(move || {
            muda::set_plume_menu_theme(theme.map(|theme| theme == Theme::Dark));
        });
        let _ = window.set_theme(theme);
        #[cfg(windows)]
        {
            let slate = !custom && matches!(self.theme, ColorTheme::Slate);
            let native = window.clone();
            let _ = window.run_on_main_thread(move || {
                if let Ok(handle) = native.hwnd() {
                    // This callback runs on the thread that owns the live window.
                    unsafe { muda::set_plume_slate_menu(handle.0 as isize, slate) };
                }
            });
        }
    }
}

#[derive(Serialize)]
pub struct SettingsFile {
    settings: Preferences,
    localization: Labels,
}

fn active_preferences(app: &tauri::AppHandle) -> Preferences {
    app.path()
        .app_config_dir()
        .ok()
        .and_then(|path| Preferences::read(&path.join("editor-settings.json")).ok())
        .unwrap_or_default()
}

pub fn active_labels(app: &tauri::AppHandle) -> Labels {
    active_preferences(app).language.labels()
}

pub fn install_project_menu(app: &tauri::AppHandle) -> UiResult<()> {
    let settings = active_preferences(app);
    let menu = menu::localized(app, &settings.language.labels(), settings.ai.enabled())
        .map_err(message)?;
    menu::install(app, menu).map_err(message)
}

pub fn require_ai(app: &tauri::AppHandle) -> UiResult<AiPreferences> {
    let path = app
        .path()
        .app_config_dir()
        .map_err(message)?
        .join("editor-settings.json");
    let mut settings = Preferences::read(&path)?;
    if !settings.ai.enabled() {
        return Err(settings.language.labels().get("enable-ai-required").into());
    }
    settings.ai.account_root = Some(crate::subscription::account_root(app)?);
    settings.ai.language = settings.language;
    if let Some(server @ AiProvider::Local(_)) = settings.ai.provider {
        settings.ai.local_key = crate::local_key::load(app, server)?;
    }
    Ok(settings.ai)
}

/// The saved local server at `endpoint`. A workflow keeps the address it was
/// prepared for, and only the key of that server may go there.
pub fn local_server_at(app: &tauri::AppHandle, endpoint: &str) -> Option<AiProvider> {
    active_preferences(app).ai.server_at(endpoint)
}

#[tauri::command]
pub async fn installed_font_families() -> UiResult<Vec<String>> {
    tauri::async_runtime::spawn_blocking(|| {
        let mut context = parley::FontContext::new();
        context
            .collection
            .family_names()
            .filter(|name| {
                !name.trim().is_empty()
                    && *name != "@system"
                    && name.chars().count() <= 80
                    && !name.chars().any(char::is_control)
            })
            .map(str::to_owned)
            .collect()
    })
    .await
    .map_err(message)
}

#[tauri::command]
pub fn load_preferences(window: tauri::WebviewWindow) -> UiResult<SettingsFile> {
    let path = window
        .path()
        .app_config_dir()
        .map_err(message)?
        .join("editor-settings.json");
    let settings = Preferences::read(&path)
        .map_err(|error| format!("Could not read {}. {error}", path.display()))?;
    settings.apply_theme(&window);
    let localization = settings.language.labels();
    Ok(SettingsFile {
        settings,
        localization,
    })
}

#[tauri::command]
pub fn open_settings_folder(window: tauri::WebviewWindow) -> UiResult<()> {
    let directory = window.path().app_config_dir().map_err(message)?;
    fs::create_dir_all(&directory).map_err(message)?;
    crate::themes::open_path(&directory)
}

/// The notices of the open-source components, which only the installed app carries.
fn licences(window: &tauri::WebviewWindow) -> Option<std::path::PathBuf> {
    let page = window.path().resource_dir().ok()?;
    let page = page.join("licences").join("third-party-notices.html");
    page.is_file().then_some(page)
}

#[tauri::command]
pub fn licences_installed(window: tauri::WebviewWindow) -> bool {
    licences(&window).is_some()
}

#[tauri::command]
pub fn open_licences(window: tauri::WebviewWindow) -> UiResult<()> {
    licences(&window).map_or(Ok(()), |page| crate::themes::open_path(&page))
}

#[tauri::command]
pub fn save_preferences(
    window: tauri::WebviewWindow,
    desktop: tauri::State<'_, Desktop>,
    mut settings: Preferences,
) -> UiResult<SettingsFile> {
    settings.validate()?;
    let _guard = desktop.preferences.lock().map_err(message)?;
    let directory = window.path().app_config_dir().map_err(message)?;
    fs::create_dir_all(&directory).map_err(message)?;
    let path = directory.join("editor-settings.json");
    // Keep an unreadable or newer file intact so it can be recovered by the author.
    let previous = Preferences::read(&path)?;
    settings.translation_languages = previous.translation_languages;
    let localization = settings.language.labels();
    let new_menu = (desktop.has_project()?
        && (previous.language != settings.language
            || previous.ai.enabled() != settings.ai.enabled()))
    .then(|| menu::localized(window.app_handle(), &localization, settings.ai.enabled()))
    .transpose()
    .map_err(message)?;
    let bytes = serde_json::to_vec_pretty(&settings).map_err(message)?;
    // A later server may take the number of a removed one, but not its key.
    for server in previous.ai.local_servers() {
        if !settings.ai.local_servers().any(|kept| kept == server) {
            crate::local_key::remove(window.app_handle(), server)?;
        }
    }
    write_file(&path, &bytes)?;
    settings.apply_theme(&window);
    if let Some(new_menu) = new_menu {
        menu::install(window.app_handle(), new_menu).map_err(message)?;
    }
    Ok(SettingsFile {
        settings,
        localization,
    })
}

#[tauri::command]
pub fn update_translation_language(
    window: tauri::WebviewWindow,
    desktop: tauri::State<'_, Desktop>,
    language: Locale,
    choice: LanguageChoice,
) -> UiResult<TranslationLanguages> {
    let _guard = desktop.preferences.lock().map_err(message)?;
    let directory = window.path().app_config_dir().map_err(message)?;
    fs::create_dir_all(&directory).map_err(message)?;
    let path = directory.join("editor-settings.json");
    let mut settings = Preferences::read(&path)?;
    settings.translation_languages.update(language, choice);
    write_file(
        &path,
        &serde_json::to_vec_pretty(&settings).map_err(message)?,
    )?;
    Ok(settings.translation_languages)
}

pub fn write_file(path: &Path, bytes: &[u8]) -> UiResult<()> {
    let directory = path.parent().ok_or("Choose a destination folder.")?;
    let mut temporary = tempfile::NamedTempFile::new_in(directory).map_err(message)?;
    temporary.write_all(bytes).map_err(message)?;
    temporary.as_file().sync_all().map_err(message)?;
    temporary.persist(path).map_err(message)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn editor_themes_round_trip_without_changing_the_default() {
        for theme in [
            "light",
            "neutral_light",
            "dark",
            "charcoal",
            "slate",
            "system",
        ] {
            let settings: Preferences =
                serde_json::from_value(serde_json::json!({ "theme": theme })).unwrap();
            assert_eq!(serde_json::to_value(settings).unwrap()["theme"], theme);
        }
        assert!(matches!(Preferences::default().theme, ColorTheme::Light));
    }

    #[test]
    fn appearance_round_trips_and_rejects_invalid_overrides() {
        let legacy: Preferences =
            serde_json::from_str(r#"{"theme":"dark","font_size":19}"#).unwrap();
        assert_eq!(legacy.font_size, 19);
        assert!(legacy.appearance.accent.is_empty());
        assert!(legacy.appearance.styles.is_empty());
        assert!(!legacy.appearance.quick_font_size);

        let mut settings: Preferences = serde_json::from_str(
            r##"{"appearance":{
                "accent":"#aabbcc",
                "interface_font":"Arial",
                "text_font":"Georgia",
                "monospace_font":"Consolas",
                "quick_font_size":true,
                "styles":[{"kind":"theme","name":"paper.css","css":":scope { --paper: #fff; }","enabled":true}]
            }}"##,
        )
        .unwrap();
        assert!(settings.validate().is_ok());
        let encoded = serde_json::to_string(&settings).unwrap();
        let recovered: Preferences = serde_json::from_str(&encoded).unwrap();
        assert!(recovered.appearance.quick_font_size);
        assert_eq!(recovered.appearance.accent, "#aabbcc");
        assert_eq!(
            recovered.appearance.styles[0].css,
            ":scope { --paper: #fff; }"
        );
        let mut second_style = settings.appearance.styles[0].clone();
        second_style.name = "ink.css".into();
        settings.appearance.styles.push(second_style);
        assert!(settings.validate().is_err());
        settings.appearance.styles[1].enabled = false;
        assert!(settings.validate().is_ok());
        settings.appearance.accent = "red".into();
        assert!(settings.validate().is_err());
    }

    #[test]
    fn settings_file_keeps_chosen_values_and_loads_old_defaults() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("editor-settings.json");
        assert_eq!(Preferences::read(&path).unwrap().indent_width, 4);
        write_file(&path, br#"{"version":1,"theme":"dark","indent_width":3}"#).unwrap();
        let mut settings = Preferences::read(&path).unwrap();
        assert!(matches!(settings.theme, ColorTheme::Dark));
        assert_eq!(settings.indent_width, 3);
        assert_eq!(settings.font_size, 17);
        assert!(settings.diagnostics_enabled);
        assert_eq!(settings.diagnostics_delay_ms, 750);
        assert!(settings.sync_preview_scroll);
        assert!(!settings.show_line_numbers);
        assert!(!settings.show_format_toolbar);
        assert!(!settings.focus_show_workspaces);
        assert!(!settings.focus_show_chapters);
        assert!(settings.focus_show_modes);
        assert!(settings.focus_show_status);
        assert!(settings.focus_show_line_numbers);
        assert!(settings.focus_show_format_toolbar);
        assert!(!settings.confirm_assistant_actions);
        assert!(settings.book_research);
        assert!(!settings.ai.enabled());
        assert_eq!(settings.language, Language::System);
        assert!(!settings.reopen_last_project);
        settings.language = Language::Es;
        settings.reopen_last_project = true;
        settings.sync_preview_scroll = false;
        settings.show_line_numbers = true;
        settings.show_format_toolbar = true;
        settings.focus_show_workspaces = true;
        settings.focus_show_chapters = true;
        settings.focus_show_modes = false;
        settings.focus_show_status = false;
        settings.focus_show_line_numbers = false;
        settings.focus_show_format_toolbar = false;
        settings.confirm_assistant_actions = true;
        settings.book_research = false;
        settings.spellcheck = false;
        let french: Locale = "fr-CA".parse().unwrap();
        let english: Locale = "en-GB".parse().unwrap();
        settings
            .translation_languages
            .update(french.clone(), LanguageChoice::Prefer);
        settings
            .translation_languages
            .update(english.clone(), LanguageChoice::Opened);
        settings
            .translation_languages
            .update(french.clone(), LanguageChoice::Opened);
        settings
            .translation_languages
            .update(english.clone(), LanguageChoice::Opened);
        write_file(&path, &serde_json::to_vec(&settings).unwrap()).unwrap();
        let stored = Preferences::read(&path).unwrap();
        assert_eq!(stored.language, Language::Es);
        assert!(stored.reopen_last_project);
        assert!(!stored.spellcheck);
        assert!(!stored.sync_preview_scroll);
        assert!(stored.show_line_numbers);
        assert!(stored.show_format_toolbar);
        assert!(stored.focus_show_workspaces);
        assert!(stored.focus_show_chapters);
        assert!(!stored.focus_show_modes);
        assert!(!stored.focus_show_status);
        assert!(!stored.focus_show_line_numbers);
        assert!(!stored.focus_show_format_toolbar);
        assert!(stored.confirm_assistant_actions);
        assert!(!stored.book_research);
        assert_eq!(
            stored.translation_languages.usage,
            [
                TargetLanguageUsage {
                    language: english,
                    openings: 2
                },
                TargetLanguageUsage {
                    language: french.clone(),
                    openings: 1
                }
            ]
        );
        assert_eq!(stored.translation_languages.preferred, Some(french));
        write_file(&path, br#"{"version":2}"#).unwrap();
        assert!(Preferences::read(&path).is_err());
    }

    #[test]
    fn assisted_mode_requires_a_valid_explicit_connection() {
        let mut settings = Preferences {
            ai: AiPreferences {
                enabled: true,
                ..AiPreferences::default()
            },
            ..Preferences::default()
        };
        assert!(settings.validate().is_err());
        settings.ai.provider = Some(AiProvider::Mock);
        let (openai, local) = settings.ai.plans().unwrap();
        assert!(openai.is_none() && local.is_none());

        settings.ai.provider = Some(AiProvider::Local(1));
        settings.ai.output_limit = None;
        assert!(settings.ai.follows_server());
        assert!(settings.validate().is_ok());
        settings.ai.endpoint = "https://example.invalid".into();
        assert!(settings.validate().is_err());
        settings.ai.endpoint = "http://127.0.0.1:8080".into();
        assert!(settings.ai.plans().is_err());
        settings.ai.output_limit = Some(1024);
        settings.ai.model = "fixture-model".into();
        settings.ai.context_window = Some(4096);
        let (openai, local) = settings.ai.plans().unwrap();
        assert!(openai.is_none());
        assert_eq!(local.unwrap().endpoint, "http://127.0.0.1:8080");
        settings.ai.endpoint = "https://example.invalid".into();
        assert!(settings.validate().is_err());

        settings.ai.enabled = false;
        assert!(settings.validate().is_ok());
        settings.ai.provider = Some(AiProvider::Openai);
        let (openai, local) = settings.ai.plans().unwrap();
        assert_eq!(openai.unwrap().model, "fixture-model");
        assert!(local.is_none());
        assert!(!settings.ai.enabled());

        settings.ai.enabled = true;
        settings.ai.provider = Some(AiProvider::Chatgpt);
        settings.ai.context_window = Some(8192);
        assert!(settings.validate().is_ok());
        assert!(settings.ai.plans().is_err());
        assert!(settings.ai.passage_connection(AiTask::Rewrite).is_err());
        settings.ai.account_root = Some("subscriptions".into());
        assert!(matches!(
            settings.ai.passage_connection(AiTask::Rewrite).unwrap(),
            PassageConnection::Subscription(plan)
                if plan.provider == "openai" && plan.model == "fixture-model"
        ));
        settings.ai.model = "bad model".into();
        assert!(settings.validate().is_err());
    }

    #[test]
    fn plan_effort_is_task_specific_and_legacy_settings_still_load() {
        let mut settings: Preferences = serde_json::from_str(
            r#"{
                "inspector_open": true,
                "ai": {
                    "enabled": true, "provider": "chatgpt", "model": "fixture",
                    "context_window": 8192, "effort": "medium"
                }
            }"#,
        )
        .unwrap();
        assert!(settings.validate().is_ok());
        assert!(
            serde_json::to_value(&settings)
                .unwrap()
                .get("inspector_open")
                .is_none()
        );
        settings.ai.account_root = Some("fixture-subscriptions".into());
        let effort = |settings: &Preferences, task| {
            let PassageConnection::Subscription(plan) =
                settings.ai.passage_connection(task).unwrap()
            else {
                panic!("expected the subscription route");
            };
            plan.effort
        };
        assert_eq!(effort(&settings, AiTask::Review).as_deref(), Some("medium"));

        settings.ai.efforts = Some(PerTask {
            rewrite: Some("low".into()),
            review: Some("high".into()),
            question: None,
            page: None,
        });
        assert_eq!(effort(&settings, AiTask::Rewrite).as_deref(), Some("low"));
        assert_eq!(effort(&settings, AiTask::Review).as_deref(), Some("high"));
        assert_eq!(effort(&settings, AiTask::Question), None);
        settings.ai.efforts.as_mut().unwrap().question = Some("bad effort".into());
        assert!(settings.validate().is_err());

        settings.ai.efforts.as_mut().unwrap().question = None;
        settings.ai.provider = Some(AiProvider::Local(1));
        let local_effort = |settings: &Preferences, task| match settings.ai.passage_connection(task)
        {
            Ok(PassageConnection::Local(plan)) => plan.effort,
            _ => panic!("expected a local connection"),
        };
        assert_eq!(
            local_effort(&settings, AiTask::Rewrite).as_deref(),
            Some("low")
        );
        assert_eq!(local_effort(&settings, AiTask::Question), None);
        assert_eq!(settings.ai.plans().unwrap().1.unwrap().effort, None);
    }

    #[test]
    fn task_models_override_the_connection_model_and_trial_replaces_one_task() {
        let mut settings: Preferences = serde_json::from_str(
            r#"{
                "ai": {
                    "enabled": true, "provider": "openai", "model": "fixture",
                    "context_window": 8192, "effort": "medium",
                    "models": { "review": "fixture-large", "question": " " }
                }
            }"#,
        )
        .unwrap();
        assert!(settings.validate().is_ok());
        let model = |settings: &Preferences, task| match settings.ai.passage_connection(task) {
            Ok(PassageConnection::OpenAi(plan)) => (plan.model, plan.effort),
            _ => panic!("expected the metered route"),
        };
        assert_eq!(model(&settings, AiTask::Rewrite).0, "fixture");
        assert_eq!(model(&settings, AiTask::Review).0, "fixture-large");
        assert_eq!(model(&settings, AiTask::Question).0, "fixture");
        assert_eq!(settings.ai.plans().unwrap().0.unwrap().model, "fixture");
        let stored = serde_json::to_value(&settings).unwrap();
        assert_eq!(stored["ai"]["models"]["review"], "fixture-large");

        settings.ai.models.as_mut().unwrap().rewrite = Some("bad model".into());
        assert!(settings.validate().is_err());
        settings.ai.models.as_mut().unwrap().rewrite = None;

        let candidate: Candidate =
            serde_json::from_str(r#"{"model":" fixture-small ","effort":"high"}"#).unwrap();
        settings
            .ai
            .try_candidate(AiTask::Review, candidate)
            .unwrap();
        assert!(settings.ai.exact_model);
        assert_eq!(
            model(&settings, AiTask::Review),
            ("fixture-small".into(), Some("high".into()))
        );
        // The other tasks keep the saved model and the legacy effort.
        assert_eq!(
            model(&settings, AiTask::Rewrite),
            ("fixture".into(), Some("medium".into()))
        );
        let empty: Candidate = serde_json::from_str(r#"{"model":" ","effort":null}"#).unwrap();
        assert!(settings.ai.try_candidate(AiTask::Review, empty).is_err());
        let default_effort: Candidate =
            serde_json::from_str(r#"{"model":"fixture","effort":""}"#).unwrap();
        settings
            .ai
            .try_candidate(AiTask::Review, default_effort)
            .unwrap();
        assert_eq!(model(&settings, AiTask::Review), ("fixture".into(), None));

        // Another connection takes over this run only; the metered API
        // stays limited to the saved connection.
        let mut local = settings.clone();
        local.ai.provider = Some(AiProvider::Local(1));
        let api: Candidate =
            serde_json::from_str(r#"{"connection":"openai","model":"fixture"}"#).unwrap();
        assert!(local.ai.try_candidate(AiTask::Review, api).is_err());
        let plan: Candidate = serde_json::from_str(
            r#"{"connection":"chatgpt","model":"gpt-fixture","effort":"low"}"#,
        )
        .unwrap();
        local.ai.try_candidate(AiTask::Review, plan).unwrap();
        assert!(local.ai.provider == Some(AiProvider::Chatgpt));
        assert_eq!(local.ai.context_window, None);
        assert_eq!(local.ai.output_limit, Some(PLAN_OUTPUT_LIMIT));
        let server: Candidate =
            serde_json::from_str(r#"{"connection":"local","model":"qwen-fixture"}"#).unwrap();
        settings.ai.try_candidate(AiTask::Review, server).unwrap();
        assert!(settings.ai.follows_server());
        assert_eq!(settings.ai.task_model(Some(AiTask::Review)), "qwen-fixture");
    }

    #[test]
    fn a_task_can_use_another_connection_than_the_main_one() {
        let read = |connections: &str, models: &str| -> Preferences {
            serde_json::from_str(&format!(
                r#"{{ "ai": {{
                    "enabled": true, "provider": "local", "model": "served",
                    "context_window": null, "efforts": {{ "review": "high" }},
                    "connections": {connections}, "models": {models}
                }} }}"#
            ))
            .unwrap()
        };
        let mut settings = read(
            r#"{ "review": "chatgpt", "question": "local" }"#,
            r#"{ "review": "gpt-fixture" }"#,
        );
        assert!(settings.validate().is_ok());
        let stored = serde_json::to_value(&settings).unwrap();
        assert_eq!(stored["ai"]["connections"]["review"], "chatgpt");
        // The other tasks stay on the main connection.
        for task in [AiTask::Rewrite, AiTask::Question] {
            let mut run = settings.ai.clone();
            run.follow_task(task).unwrap();
            assert!(run.provider == Some(AiProvider::Local(1)));
            assert_eq!(run.task_model(Some(task)), "served");
        }
        let run = &mut settings.ai;
        run.account_root = Some("fixture-subscriptions".into());
        run.follow_task(AiTask::Review).unwrap();
        run.context_window = Some(PLAN_CONTEXT_WINDOW);
        match run.passage_connection(AiTask::Review).unwrap() {
            PassageConnection::Subscription(plan) => {
                assert_eq!(plan.model, "gpt-fixture");
                assert_eq!(plan.effort.as_deref(), Some("high"));
            }
            _ => panic!("expected the plan"),
        }

        // A plan needs the name of a model, and the metered API stays the main connection.
        assert!(read(r#"{ "review": "chatgpt" }"#, "{}").validate().is_err());
        assert!(
            read(r#"{ "review": "openai" }"#, r#"{ "review": "gpt" }"#)
                .validate()
                .is_err()
        );
        // The local server runs what it has loaded, not the main connection's model.
        let mut plan = read(r#"{ "question": "local" }"#, "{}");
        plan.ai.provider = Some(AiProvider::Chatgpt);
        plan.ai.context_window = Some(8_192);
        assert!(plan.validate().is_ok());
        plan.ai.follow_task(AiTask::Question).unwrap();
        assert!(plan.ai.follows_server());
        assert_eq!(plan.ai.task_model(Some(AiTask::Question)), "");
    }

    #[test]
    fn every_source_can_serve_a_task_with_the_limits_entered_for_it() {
        let mut settings: Preferences = serde_json::from_str(
            r#"{ "ai": {
                "enabled": true, "provider": "local", "model": "", "context_window": null,
                "output_limit": null, "sources": ["local", "openai", "chatgpt"],
                "connections": { "review": "openai" }, "models": { "review": "gpt-api" },
                "entered": { "openai": { "models": ["gpt-api"], "context_window": 200000, "output_limit": 4096 } }
            } }"#,
        )
        .unwrap();
        assert!(settings.validate().is_ok());
        let stored = serde_json::to_value(&settings).unwrap();
        assert_eq!(stored["ai"]["sources"][2], "chatgpt");
        assert_eq!(stored["ai"]["entered"]["openai"]["models"][0], "gpt-api");
        let mut run = settings.ai.clone();
        run.follow_task(AiTask::Review).unwrap();
        match run.passage_connection(AiTask::Review).unwrap() {
            PassageConnection::OpenAi(plan) => {
                assert_eq!(plan.model, "gpt-api");
                assert_eq!(
                    (plan.context_window, plan.max_output_tokens),
                    (200_000, 4_096)
                );
            }
            _ => panic!("expected the metered API"),
        }
        // A server that reports no window uses the one entered for it, whatever the main source.
        settings.ai.entered = Some(EnteredSources {
            local: Some(EnteredSource {
                context_window: Some(8_192),
                output_limit: Some(1_024),
                ..EnteredSource::default()
            }),
            openai: None,
        });
        settings.ai.provider = Some(AiProvider::Chatgpt);
        settings.ai.connections = None;
        assert!(settings.ai.move_to(AiProvider::Openai).is_err());
        settings.ai.move_to(AiProvider::Local(1)).unwrap();
        assert_eq!(settings.ai.limits(None).unwrap().1, 8_192);
    }

    #[test]
    fn each_local_server_keeps_its_own_address_and_key() {
        let settings: Preferences = serde_json::from_str(
            r#"{ "ai": {
                "enabled": true, "provider": "local", "model": "small", "endpoint": "http://127.0.0.1:9000",
                "context_window": null, "output_limit": null, "sources": ["local", "local-2"],
                "connections": { "review": "local-2" }, "models": { "review": "large" },
                "servers": [
                    { "id": "local", "name": "", "endpoint": "http://127.0.0.1:9000" },
                    { "id": "local-2", "name": "Strata", "endpoint": "http://127.0.0.1:9100/",
                      "context_window": 32768, "output_limit": 2048 }
                ]
            } }"#,
        )
        .unwrap();
        assert!(settings.validate().is_ok());
        let stored = serde_json::to_value(&settings).unwrap();
        assert_eq!(stored["ai"]["connections"]["review"], "local-2");
        assert_eq!(stored["ai"]["servers"][1]["name"], "Strata");
        let mut run = settings.ai.clone();
        assert_eq!(run.local_endpoint(), "http://127.0.0.1:9000");
        run.local_key = Some(ApiKey::new("synthetic-key-of-the-first").unwrap());
        run.follow_task(AiTask::Review).unwrap();
        assert!(run.local_key.is_none());
        match run.passage_connection(AiTask::Review).unwrap() {
            PassageConnection::Local(plan) => {
                assert_eq!(plan.endpoint, "http://127.0.0.1:9100/");
                assert_eq!(
                    (plan.model.as_str(), plan.context_window),
                    ("large", 32_768)
                );
            }
            _ => panic!("expected the second local server"),
        }
        // A workflow only gets the key of the server it was prepared for.
        let at = |endpoint| settings.ai.server_at(endpoint);
        assert_eq!(at("http://127.0.0.1:9100"), Some(AiProvider::Local(2)));
        assert_eq!(at("http://127.0.0.1:9200"), None);
        // A server that is not saved has no address, not that of the first one.
        run.move_to(AiProvider::Local(3)).unwrap();
        assert_eq!(run.local_endpoint(), "");
        assert!(run.validate().is_err());
        for id in [
            "local-1",
            "local-02",
            "local-0",
            "local-300",
            "local-x",
            "other",
        ] {
            assert!(AiProvider::try_from(id.to_owned()).is_err(), "{id}");
        }
    }

    #[test]
    fn the_text_of_a_page_follows_the_questions_until_it_has_its_own_choice() {
        let run = |connections: &str, models: &str, task: AiTask| {
            let mut settings: Preferences = serde_json::from_str(&format!(
                r#"{{ "ai": {{
                    "enabled": true, "provider": "chatgpt", "model": "gpt-main",
                    "context_window": 128000, "efforts": {{ "question": "high" }},
                    "connections": {connections}, "models": {models}
                }} }}"#
            ))
            .unwrap();
            assert!(settings.validate().is_ok());
            settings.ai.follow_task(task).unwrap();
            let is_local = settings.ai.provider == Some(AiProvider::Local(1));
            (
                is_local,
                settings.ai.task_model(Some(task)).to_owned(),
                settings.ai.task_effort(task),
            )
        };
        let effort = Some("high".to_owned());
        let expected = |is_local, model: &str| (is_local, model.to_owned(), effort.clone());
        let local = r#"{ "question": "local" }"#;
        let small = r#"{ "question": "small" }"#;
        assert!(run("null", small, AiTask::Page) == expected(false, "small"));
        assert!(run(local, small, AiTask::Page) == expected(true, "small"));
        // On the main connection, the model of the questions means nothing.
        let apart = r#"{ "question": "local", "page": "chatgpt" }"#;
        assert!(run(apart, small, AiTask::Page) == expected(false, "gpt-main"));
        assert!(run(apart, small, AiTask::Question) == expected(true, "small"));
        let own = r#"{ "question": "small", "page": "gpt-writer" }"#;
        assert!(run(apart, own, AiTask::Page) == expected(false, "gpt-writer"));
        assert!(run(r#"{ "page": "local" }"#, "null", AiTask::Page) == expected(true, ""));
    }
}
