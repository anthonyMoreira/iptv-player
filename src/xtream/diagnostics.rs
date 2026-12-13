use std::net::{IpAddr, SocketAddr};
use std::time::{Duration, Instant};

use chrono::Utc;
use tokio::net::{lookup_host, TcpStream};
use url::Url;

use super::client::{
    build_reqwest_client, collect_error_chain, describe_os_error_code_fr, extract_os_error_code,
    format_reqwest_error_details, format_reqwest_error_summary_fr, preview_body,
    summarize_interesting_headers, XtreamConnectionOptions,
};
use super::models::AuthResponse;
use super::url_parser::XtreamCredentials;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiagnosticStatus {
    Pending,
    Running,
    Pass,
    Warning,
    Fail,
    Skipped,
}

impl DiagnosticStatus {
    pub fn icon(self) -> &'static str {
        match self {
            DiagnosticStatus::Pending => "•",
            DiagnosticStatus::Running => "…",
            DiagnosticStatus::Pass => "✓",
            DiagnosticStatus::Warning => "⚠",
            DiagnosticStatus::Fail => "✕",
            DiagnosticStatus::Skipped => "–",
        }
    }

    pub fn label_fr(self) -> &'static str {
        match self {
            DiagnosticStatus::Pending => "En attente",
            DiagnosticStatus::Running => "En cours",
            DiagnosticStatus::Pass => "OK",
            DiagnosticStatus::Warning => "Attention",
            DiagnosticStatus::Fail => "Échec",
            DiagnosticStatus::Skipped => "Ignoré",
        }
    }
}

#[derive(Debug, Clone)]
pub struct DiagnosticStep {
    pub id: &'static str,
    pub title: String,
    pub status: DiagnosticStatus,
    pub duration_ms: Option<u64>,
    pub summary: String,
    pub details: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiagnosticSeverity {
    Success,
    FixAvailable,
    Warning,
    Critical,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DiagnosticFixAction {
    ApplyOptions(XtreamConnectionOptions),
    ChangeBaseUrl {
        new_base_url: String,
        options: XtreamConnectionOptions,
    },
}

#[derive(Debug, Clone)]
pub struct DiagnosticFix {
    pub label: String,
    pub description: String,
    pub action: DiagnosticFixAction,
}

#[derive(Debug, Clone)]
pub struct DiagnosticConclusion {
    pub severity: DiagnosticSeverity,
    pub headline: String,
    pub likely_causes: Vec<String>,
    pub recommendations: Vec<String>,
    pub fixes: Vec<DiagnosticFix>,
}

#[derive(Debug, Clone)]
pub struct DiagnosticReport {
    pub timestamp_utc: String,
    pub app_version: String,
    pub base_url: String,
    pub target_url: String,
    pub active_options: XtreamConnectionOptions,
    pub original_error: Option<String>,
    pub steps: Vec<DiagnosticStep>,
    pub conclusion: Option<DiagnosticConclusion>,
    pub finished: bool,
}

impl DiagnosticReport {
    pub fn new_initial(
        creds: &XtreamCredentials,
        active_options: XtreamConnectionOptions,
        original_error: Option<String>,
        app_version: &str,
    ) -> Self {
        let step_defs = [
            ("url_parse", "1. Analyse de l'URL et des paramètres"),
            ("internet", "2. Connectivité Internet générale"),
            ("proxy", "3. Détection des proxys (Windows et environnement)"),
            ("dns", "4. Résolution DNS du serveur IPTV"),
            ("tcp", "5. Connexion TCP directe vers le serveur et le port"),
            ("http_current", "6. Requête HTTP/TLS avec la configuration actuelle"),
            ("proxy_probe", "7. Test de contournement / utilisation du proxy"),
            ("alt_probes", "8. Sondes alternatives (HTTP/HTTPS et User-Agent)"),
        ];

        let steps = step_defs
            .into_iter()
            .map(|(id, title)| DiagnosticStep {
                id,
                title: title.to_string(),
                status: DiagnosticStatus::Pending,
                duration_ms: None,
                summary: "En attente...".to_string(),
                details: String::new(),
            })
            .collect();

        Self {
            timestamp_utc: Utc::now().format("%Y-%m-%d %H:%M:%S UTC").to_string(),
            app_version: app_version.to_string(),
            base_url: creds.base_url.clone(),
            target_url: creds.player_api_url(None, &[]),
            active_options,
            original_error,
            steps,
            conclusion: None,
            finished: false,
        }
    }

    pub fn apply_update(&mut self, update: DiagnosticUpdate) {
        match update {
            DiagnosticUpdate::StepStarted { id } => {
                if let Some(step) = self.steps.iter_mut().find(|s| s.id == id) {
                    step.status = DiagnosticStatus::Running;
                    step.summary = "Test en cours...".to_string();
                }
            }
            DiagnosticUpdate::StepCompleted(completed) => {
                if let Some(step) = self.steps.iter_mut().find(|s| s.id == completed.id) {
                    *step = completed;
                }
            }
            DiagnosticUpdate::Finished(conclusion) => {
                self.conclusion = Some(conclusion);
                self.finished = true;
            }
        }
    }

    /// Formats the complete diagnostic report in plain text (unmasked URL/credentials)
    /// for easy copy-paste sharing.
    pub fn format_plain_text(&self) -> String {
        let mut out = String::new();
        out.push_str("=== RAPPORT DE DIAGNOSTIC RÉSEAU — LECTEUR IPTV ===\n");
        out.push_str(&format!("Date : {}\n", self.timestamp_utc));
        out.push_str(&format!("Version : v{}\n", self.app_version));
        out.push_str(&format!("OS : {} ({})\n", std::env::consts::OS, std::env::consts::ARCH));
        out.push_str(&format!("Serveur : {}\n", self.base_url));
        out.push_str(&format!("URL complète testée : {}\n", self.target_url));
        out.push_str(&format!("Options actives : {}\n", self.active_options.describe_fr()));

        if let Some(orig) = &self.original_error {
            out.push_str("\n--- Erreur d'origine ---\n");
            out.push_str(orig.trim());
            out.push('\n');
        }

        out.push_str("\n--- Résultats des étapes ---\n");
        for step in &self.steps {
            let dur = step
                .duration_ms
                .map(|ms| format!(" ({ms} ms)"))
                .unwrap_or_default();
            out.push_str(&format!(
                "\n[{} {}] {}{}\nRésumé : {}\n",
                step.status.icon(),
                step.status.label_fr(),
                step.title,
                dur,
                step.summary
            ));
            if !step.details.trim().is_empty() {
                for line in step.details.lines() {
                    out.push_str(&format!("  {line}\n"));
                }
            }
        }

        if let Some(conclusion) = &self.conclusion {
            out.push_str("\n--- Diagnostic & Recommandations ---\n");
            out.push_str(&format!("Conclusion : {}\n", conclusion.headline));
            if !conclusion.likely_causes.is_empty() {
                out.push_str("Causes probables :\n");
                for c in &conclusion.likely_causes {
                    out.push_str(&format!("  - {c}\n"));
                }
            }
            if !conclusion.recommendations.is_empty() {
                out.push_str("Actions recommandées :\n");
                for r in &conclusion.recommendations {
                    out.push_str(&format!("  - {r}\n"));
                }
            }
            if !conclusion.fixes.is_empty() {
                out.push_str("Solutions automatiques détectées :\n");
                for fix in &conclusion.fixes {
                    out.push_str(&format!("  * {} ({})\n", fix.label, fix.description));
                }
            }
        }

        out
    }
}

#[derive(Debug, Clone)]
pub enum DiagnosticUpdate {
    StepStarted { id: &'static str },
    StepCompleted(DiagnosticStep),
    Finished(DiagnosticConclusion),
}

#[derive(Debug, Clone, Default)]
struct ProxyEnvironmentInfo {
    env_vars: Vec<(String, String)>,
    windows_proxy_enabled: bool,
    windows_proxy_server_raw: Option<String>,
    windows_proxy_url: Option<String>,
    windows_auto_config_url: Option<String>,
    windows_proxy_override: Option<String>,
    windows_query_note: Option<String>,
}

impl ProxyEnvironmentInfo {
    fn has_active_env_proxy(&self) -> bool {
        self.env_vars.iter().any(|(k, v)| {
            let ku = k.to_ascii_uppercase();
            !v.trim().is_empty() && (ku == "HTTP_PROXY" || ku == "HTTPS_PROXY" || ku == "ALL_PROXY")
        })
    }
}

#[derive(Debug, Clone)]
enum HttpProbeOutcome {
    AuthOk {
        status: u16,
        final_url: String,
        account_status: String,
        headers: String,
        duration_ms: u64,
    },
    AuthRejected {
        status: u16,
        final_url: String,
        account_status: String,
        headers: String,
        duration_ms: u64,
    },
    HttpError {
        status: u16,
        reason: String,
        final_url: String,
        headers: String,
        body_preview: String,
        is_cloudflare: bool,
        is_proxy_auth: bool,
        duration_ms: u64,
    },
    NonJson {
        status: u16,
        final_url: String,
        headers: String,
        body_preview: String,
        is_html: bool,
        is_cloudflare: bool,
        serde_err: String,
        duration_ms: u64,
    },
    TransportError {
        summary: String,
        details: String,
        is_tls: bool,
        is_timeout: bool,
        is_proxy: bool,
        os_code: Option<i32>,
        duration_ms: u64,
    },
}

impl HttpProbeOutcome {
    fn is_xtream_reachable(&self) -> bool {
        matches!(
            self,
            HttpProbeOutcome::AuthOk { .. } | HttpProbeOutcome::AuthRejected { .. }
        )
    }

    fn is_auth_ok(&self) -> bool {
        matches!(self, HttpProbeOutcome::AuthOk { .. })
    }
}

#[derive(Default)]
struct DiagFacts {
    scheme: String,
    host: String,
    port: u16,
    internet_tcp_ok: bool,
    internet_http_ok: bool,
    internet_os_code: Option<i32>,
    proxy_info: ProxyEnvironmentInfo,
    dns_ok: bool,
    dns_sinkhole: bool,
    dns_private_ip: bool,
    dns_os_code: Option<i32>,
    tcp_ok: bool,
    tcp_os_code: Option<i32>,
    current_probe: Option<HttpProbeOutcome>,
    fixes: Vec<DiagnosticFix>,
}

/// Executes the full automated network diagnostic wizard asynchronously, streaming step updates.
pub async fn run_diagnostics<F>(
    creds: XtreamCredentials,
    active_options: XtreamConnectionOptions,
    on_update: F,
) where
    F: Fn(DiagnosticUpdate) + Send + Sync,
{
    let mut facts = DiagFacts::default();

    // -------------------------------------------------------------------------
    // Step 1: URL validation & parsing
    // -------------------------------------------------------------------------
    on_update(DiagnosticUpdate::StepStarted { id: "url_parse" });
    let t0 = Instant::now();
    let parsed_url = Url::parse(&creds.base_url);
    let step1 = match &parsed_url {
        Ok(u) => {
            let scheme = u.scheme().to_string();
            let host = u.host_str().unwrap_or("").to_string();
            let port = u.port_or_known_default().unwrap_or(80);
            facts.scheme = scheme.clone();
            facts.host = host.clone();
            facts.port = port;

            let full_api_url = creds.player_api_url(None, &[]);
            let mut warnings = Vec::new();
            if host.eq_ignore_ascii_case("localhost") || host == "127.0.0.1" || host == "::1" {
                warnings.push("L'hôte pointe vers cette machine locale (localhost).".to_string());
            }
            if scheme == "https" && port != 443 && port != 8443 && port != 2083 && port != 2096 {
                warnings.push(format!(
                    "Port inhabituel ({port}) pour HTTPS : certains serveurs IPTV n'utilisent que HTTP sur ce port."
                ));
            }
            let status = if warnings.is_empty() {
                DiagnosticStatus::Pass
            } else {
                DiagnosticStatus::Warning
            };
            let summary = if warnings.is_empty() {
                format!("URL valide : {scheme}://{host}:{port}")
            } else {
                warnings[0].clone()
            };
            let mut details = vec![
                format!("Protocole : {scheme}"),
                format!("Hôte : {host}"),
                format!("Port : {port}"),
                format!("URL API complète : {full_api_url}"),
                format!("Options actives : {}", active_options.describe_fr()),
            ];
            for w in &warnings {
                details.push(format!("Remarque : {w}"));
            }
            DiagnosticStep {
                id: "url_parse",
                title: "1. Analyse de l'URL et des paramètres".to_string(),
                status,
                duration_ms: Some(t0.elapsed().as_millis() as u64),
                summary,
                details: details.join("\n"),
            }
        }
        Err(e) => DiagnosticStep {
            id: "url_parse",
            title: "1. Analyse de l'URL et des paramètres".to_string(),
            status: DiagnosticStatus::Fail,
            duration_ms: Some(t0.elapsed().as_millis() as u64),
            summary: format!("URL serveur invalide : {e}"),
            details: format!("base_url brut : {}\nErreur : {e}", creds.base_url),
        },
    };
    on_update(DiagnosticUpdate::StepCompleted(step1));

    // -------------------------------------------------------------------------
    // Step 2: General internet reachability (public endpoints)
    // -------------------------------------------------------------------------
    on_update(DiagnosticUpdate::StepStarted { id: "internet" });
    let t0 = Instant::now();
    let (tcp_cf, http_google) = tokio::join!(
        probe_public_tcp("1.1.1.1:443"),
        probe_public_https("https://www.google.com/generate_204")
    );
    facts.internet_tcp_ok = tcp_cf.is_ok();
    facts.internet_http_ok = http_google.is_ok();

    let mut internet_details = Vec::new();
    match &tcp_cf {
        Ok(ms) => internet_details.push(format!("TCP 1.1.1.1:443 : OK ({ms} ms)")),
        Err((msg, code)) => {
            facts.internet_os_code = *code;
            internet_details.push(format!("TCP 1.1.1.1:443 : ÉCHEC — {msg}"));
            if let Some(c) = code {
                if let Some(d) = describe_os_error_code_fr(*c) {
                    internet_details.push(format!("  -> {d}"));
                }
            }
        }
    }
    match &http_google {
        Ok((status, ms)) => {
            internet_details.push(format!(
                "HTTPS https://www.google.com/generate_204 : OK (HTTP {status}, {ms} ms)"
            ));
        }
        Err((msg, code)) => {
            if facts.internet_os_code.is_none() {
                facts.internet_os_code = *code;
            }
            internet_details.push(format!(
                "HTTPS https://www.google.com/generate_204 : ÉCHEC — {msg}"
            ));
        }
    }

    let (int_status, int_summary) = if facts.internet_tcp_ok && facts.internet_http_ok {
        (
            DiagnosticStatus::Pass,
            "Accès Internet général fonctionnel (1.1.1.1 et google.com joignables)".to_string(),
        )
    } else if facts.internet_tcp_ok {
        (
            DiagnosticStatus::Warning,
            "Connexion IP directe OK (1.1.1.1), mais échec DNS/HTTPS public (google.com)"
                .to_string(),
        )
    } else if facts.internet_http_ok {
        (
            DiagnosticStatus::Warning,
            "HTTPS public joignable, mais TCP direct vers 1.1.1.1:443 bloqué (possible proxy obligatoire)".to_string(),
        )
    } else {
        (
            DiagnosticStatus::Fail,
            "Aucun accès Internet détecté depuis l'application (hors ligne ou pare-feu bloquant)"
                .to_string(),
        )
    };
    on_update(DiagnosticUpdate::StepCompleted(DiagnosticStep {
        id: "internet",
        title: "2. Connectivité Internet générale".to_string(),
        status: int_status,
        duration_ms: Some(t0.elapsed().as_millis() as u64),
        summary: int_summary,
        details: internet_details.join("\n"),
    }));

    // -------------------------------------------------------------------------
    // Step 3: Proxy detection (env vars + Windows system registry)
    // -------------------------------------------------------------------------
    on_update(DiagnosticUpdate::StepStarted { id: "proxy" });
    let t0 = Instant::now();
    let proxy_info = tokio::task::spawn_blocking(detect_proxy_environment)
        .await
        .unwrap_or_default();
    let has_env = proxy_info.has_active_env_proxy();
    let has_win = proxy_info.windows_proxy_enabled || proxy_info.windows_auto_config_url.is_some();

    let mut proxy_lines = Vec::new();
    if proxy_info.env_vars.is_empty() {
        proxy_lines.push("Variables d'environnement proxy : aucune".to_string());
    } else {
        proxy_lines.push("Variables d'environnement détectées :".to_string());
        for (k, v) in &proxy_info.env_vars {
            proxy_lines.push(format!("  {k}={v}"));
        }
    }

    proxy_lines.push(format!(
        "Proxy système Windows (ProxyEnable) : {}",
        if proxy_info.windows_proxy_enabled {
            "Activé (1)"
        } else {
            "Désactivé (0)"
        }
    ));
    if let Some(srv) = &proxy_info.windows_proxy_server_raw {
        proxy_lines.push(format!("Serveur proxy Windows (ProxyServer) : {srv}"));
    }
    if let Some(url) = &proxy_info.windows_proxy_url {
        proxy_lines.push(format!("URL proxy interprétée : {url}"));
    }
    if let Some(pac) = &proxy_info.windows_auto_config_url {
        proxy_lines.push(format!("Script PAC Windows (AutoConfigURL) : {pac}"));
    }
    if let Some(ovr) = &proxy_info.windows_proxy_override {
        proxy_lines.push(format!("Exceptions proxy (ProxyOverride) : {ovr}"));
    }
    if let Some(note) = &proxy_info.windows_query_note {
        proxy_lines.push(format!("Info lecture registre Windows : {note}"));
    }
    proxy_lines.push(format!(
        "Configuration proxy de l'application : {}",
        if let Some(p) = &active_options.custom_proxy {
            format!("Proxy explicite ({p})")
        } else if active_options.bypass_proxy {
            "Contournement actif (no_proxy)".to_string()
        } else {
            "Variables d'environnement uniquement (le proxy registre Windows n'est pas utilisé automatiquement)".to_string()
        }
    ));

    let (proxy_status, proxy_summary) = if has_env && has_win {
        (
            DiagnosticStatus::Warning,
            "Proxy d'environnement ET proxy système Windows détectés".to_string(),
        )
    } else if has_env {
        (
            DiagnosticStatus::Warning,
            "Proxy défini dans les variables d'environnement (HTTP_PROXY/HTTPS_PROXY)".to_string(),
        )
    } else if proxy_info.windows_proxy_enabled {
        (
            DiagnosticStatus::Warning,
            format!(
                "Proxy système Windows activé ({})",
                proxy_info
                    .windows_proxy_server_raw
                    .as_deref()
                    .unwrap_or("adresse non définie")
            ),
        )
    } else if proxy_info.windows_auto_config_url.is_some() {
        (
            DiagnosticStatus::Warning,
            "Script de configuration automatique proxy (PAC) détecté dans Windows".to_string(),
        )
    } else {
        (
            DiagnosticStatus::Pass,
            "Aucun proxy système ni variable d'environnement proxy détecté".to_string(),
        )
    };
    facts.proxy_info = proxy_info;
    on_update(DiagnosticUpdate::StepCompleted(DiagnosticStep {
        id: "proxy",
        title: "3. Détection des proxys (Windows et environnement)".to_string(),
        status: proxy_status,
        duration_ms: Some(t0.elapsed().as_millis() as u64),
        summary: proxy_summary,
        details: proxy_lines.join("\n"),
    }));

    // -------------------------------------------------------------------------
    // Step 4: DNS resolution of the IPTV server
    // -------------------------------------------------------------------------
    on_update(DiagnosticUpdate::StepStarted { id: "dns" });
    let t0 = Instant::now();
    let mut resolved_addrs: Vec<SocketAddr> = Vec::new();
    let step4 = if facts.host.is_empty() {
        DiagnosticStep {
            id: "dns",
            title: "4. Résolution DNS du serveur IPTV".to_string(),
            status: DiagnosticStatus::Skipped,
            duration_ms: Some(0),
            summary: "Ignoré (URL invalide)".to_string(),
            details: String::new(),
        }
    } else if let Ok(ip) = facts.host.parse::<IpAddr>() {
        facts.dns_ok = true;
        resolved_addrs.push(SocketAddr::new(ip, facts.port));
        let host_label = facts.host.clone();
        let (status, summary) = classify_resolved_ips(&[ip], &host_label, &mut facts);
        DiagnosticStep {
            id: "dns",
            title: "4. Résolution DNS du serveur IPTV".to_string(),
            status,
            duration_ms: Some(t0.elapsed().as_millis() as u64),
            summary: if status == DiagnosticStatus::Pass {
                format!("Adresse IP directe ({ip}), pas de résolution DNS nécessaire")
            } else {
                summary
            },
            details: format!("IP cible : {ip}:{}", facts.port),
        }
    } else {
        let host_label = facts.host.clone();
        let lookup_res = tokio::time::timeout(
            Duration::from_secs(6),
            lookup_host((host_label.as_str(), facts.port)),
        )
        .await;
        match lookup_res {
            Ok(Ok(iter)) => {
                let mut addrs: Vec<SocketAddr> = iter.collect();
                // Prefer IPv4 first for cleaner TCP probing
                addrs.sort_by_key(|a| if a.is_ipv4() { 0 } else { 1 });
                addrs.dedup();
                if addrs.is_empty() {
                    DiagnosticStep {
                        id: "dns",
                        title: "4. Résolution DNS du serveur IPTV".to_string(),
                        status: DiagnosticStatus::Fail,
                        duration_ms: Some(t0.elapsed().as_millis() as u64),
                        summary: format!("Aucune adresse IP retournée pour {host_label}"),
                        details: format!(
                            "lookup_host({host_label}:{}) a retourné une liste vide",
                            facts.port
                        ),
                    }
                } else {
                    facts.dns_ok = true;
                    let ips: Vec<IpAddr> = addrs.iter().map(|a| a.ip()).collect();
                    let (status, summary) = classify_resolved_ips(&ips, &host_label, &mut facts);
                    resolved_addrs = addrs;
                    let ip_list: Vec<String> = ips.iter().map(|ip| ip.to_string()).collect();
                    DiagnosticStep {
                        id: "dns",
                        title: "4. Résolution DNS du serveur IPTV".to_string(),
                        status,
                        duration_ms: Some(t0.elapsed().as_millis() as u64),
                        summary,
                        details: format!(
                            "Hôte : {host_label}\nAdresses IP résolues ({}) : {}",
                            ip_list.len(),
                            ip_list.join(", ")
                        ),
                    }
                }
            }
            Ok(Err(io_err)) => {
                let code = io_err.raw_os_error();
                facts.dns_os_code = code;
                let mut det = vec![
                    format!("Hôte : {host_label}"),
                    format!("Erreur : {io_err}"),
                    format!("Debug : {io_err:?}"),
                ];
                if let Some(c) = code {
                    if let Some(desc) = describe_os_error_code_fr(c) {
                        det.push(desc.to_string());
                    }
                }
                DiagnosticStep {
                    id: "dns",
                    title: "4. Résolution DNS du serveur IPTV".to_string(),
                    status: DiagnosticStatus::Fail,
                    duration_ms: Some(t0.elapsed().as_millis() as u64),
                    summary: format!("Impossible de résoudre le domaine « {host_label} »"),
                    details: det.join("\n"),
                }
            }
            Err(_) => DiagnosticStep {
                id: "dns",
                title: "4. Résolution DNS du serveur IPTV".to_string(),
                status: DiagnosticStatus::Fail,
                duration_ms: Some(t0.elapsed().as_millis() as u64),
                summary: format!("Délai dépassé lors de la résolution DNS de « {host_label} »"),
                details: "Timeout après 6 secondes sur la requête DNS système.".to_string(),
            },
        }
    };
    on_update(DiagnosticUpdate::StepCompleted(step4));

    // -------------------------------------------------------------------------
    // Step 5: Raw TCP connection to host:port
    // -------------------------------------------------------------------------
    on_update(DiagnosticUpdate::StepStarted { id: "tcp" });
    let t0 = Instant::now();
    let step5 = if resolved_addrs.is_empty() {
        DiagnosticStep {
            id: "tcp",
            title: "5. Connexion TCP directe vers le serveur et le port".to_string(),
            status: DiagnosticStatus::Skipped,
            duration_ms: Some(0),
            summary: "Ignoré car aucune adresse IP n'a pu être résolue".to_string(),
            details: String::new(),
        }
    } else {
        let mut attempt_logs = Vec::new();
        let mut connected_addr: Option<(SocketAddr, u64)> = None;
        let mut last_os_code: Option<i32> = None;
        let mut timed_out = false;

        for addr in resolved_addrs.iter().take(2) {
            let attempt_start = Instant::now();
            match tokio::time::timeout(Duration::from_secs(6), TcpStream::connect(addr)).await {
                Ok(Ok(_stream)) => {
                    let ms = attempt_start.elapsed().as_millis() as u64;
                    attempt_logs.push(format!("TCP {addr} : CONNECTÉ ({ms} ms)"));
                    connected_addr = Some((*addr, ms));
                    break;
                }
                Ok(Err(io_err)) => {
                    let code = io_err.raw_os_error();
                    last_os_code = code;
                    attempt_logs.push(format!("TCP {addr} : ÉCHEC — {io_err} (os={code:?})"));
                    if let Some(c) = code {
                        if let Some(desc) = describe_os_error_code_fr(c) {
                            attempt_logs.push(format!("  -> {desc}"));
                        }
                    }
                }
                Err(_) => {
                    timed_out = true;
                    last_os_code = Some(10060);
                    attempt_logs.push(format!("TCP {addr} : TIMEOUT après 6 secondes"));
                }
            }
        }

        if let Some((addr, ms)) = connected_addr {
            facts.tcp_ok = true;
            DiagnosticStep {
                id: "tcp",
                title: "5. Connexion TCP directe vers le serveur et le port".to_string(),
                status: DiagnosticStatus::Pass,
                duration_ms: Some(t0.elapsed().as_millis() as u64),
                summary: format!("Port {} ouvert sur {} ({ms} ms)", addr.port(), addr.ip()),
                details: attempt_logs.join("\n"),
            }
        } else {
            facts.tcp_os_code = last_os_code;
            let summary = match last_os_code {
                Some(10013) => format!(
                    "Connexion TCP vers le port {} bloquée par le système / pare-feu (WSAEACCES 10013)",
                    facts.port
                ),
                Some(10061) => format!(
                    "Connexion TCP refusée sur le port {} (service fermé ou port incorrect)",
                    facts.port
                ),
                Some(10054) => format!(
                    "Connexion TCP réinitialisée sur le port {} (pare-feu ou filtrage FAI)",
                    facts.port
                ),
                _ if timed_out => format!(
                    "Délai dépassé sur le port TCP {} (pare-feu, blocage FAI ou serveur hors ligne)",
                    facts.port
                ),
                _ => format!("Impossible d'ouvrir une connexion TCP vers le port {}", facts.port),
            };
            DiagnosticStep {
                id: "tcp",
                title: "5. Connexion TCP directe vers le serveur et le port".to_string(),
                status: DiagnosticStatus::Fail,
                duration_ms: Some(t0.elapsed().as_millis() as u64),
                summary,
                details: attempt_logs.join("\n"),
            }
        }
    };
    on_update(DiagnosticUpdate::StepCompleted(step5));

    // -------------------------------------------------------------------------
    // Step 6: Current HTTP/TLS request to player_api.php (+ TLS cert sub-probe)
    // -------------------------------------------------------------------------
    on_update(DiagnosticUpdate::StepStarted { id: "http_current" });
    let t0 = Instant::now();
    let current_outcome = probe_xtream_endpoint(&creds, &active_options, Duration::from_secs(10)).await;
    let mut step6_details = format_probe_outcome_details("Requête avec configuration actuelle", &current_outcome);

    let (step6_status, step6_summary) = match &current_outcome {
        HttpProbeOutcome::AuthOk {
            status,
            account_status,
            duration_ms,
            ..
        } => (
            DiagnosticStatus::Pass,
            format!("Authentification réussie (HTTP {status}, compte : {account_status}, {duration_ms} ms)"),
        ),
        HttpProbeOutcome::AuthRejected {
            status,
            account_status,
            ..
        } => (
            DiagnosticStatus::Warning,
            format!("Serveur joignable (HTTP {status}), mais identifiants refusés (statut : {account_status})"),
        ),
        HttpProbeOutcome::HttpError {
            status,
            reason,
            is_cloudflare,
            is_proxy_auth,
            ..
        } => {
            let extra = if *is_proxy_auth {
                " — authentification proxy requise"
            } else if *is_cloudflare {
                " — protection Cloudflare détectée"
            } else {
                ""
            };
            (
                DiagnosticStatus::Fail,
                format!("Erreur HTTP {status} ({reason}){extra}"),
            )
        }
        HttpProbeOutcome::NonJson {
            status,
            is_html,
            is_cloudflare,
            ..
        } => {
            let msg = if *is_cloudflare {
                format!("HTTP {status} mais page de vérification Cloudflare reçue au lieu de JSON")
            } else if *is_html {
                format!("HTTP {status} mais page HTML reçue au lieu de JSON (portail captif, blocage FAI ou mauvaise URL)")
            } else {
                format!("HTTP {status} mais réponse JSON invalide")
            };
            (DiagnosticStatus::Fail, msg)
        }
        HttpProbeOutcome::TransportError {
            summary, is_tls, ..
        } => {
            // If TLS failed and accept_invalid_certs isn't already enabled, test it right away
            if *is_tls && !active_options.accept_invalid_certs {
                let mut relaxed_opts = active_options.clone();
                relaxed_opts.accept_invalid_certs = true;
                let relaxed =
                    probe_xtream_endpoint(&creds, &relaxed_opts, Duration::from_secs(8)).await;
                step6_details.push_str("\n\n");
                step6_details.push_str(&format_probe_outcome_details(
                    "Sous-test TLS sans vérification du certificat",
                    &relaxed,
                ));
                if relaxed.is_xtream_reachable() {
                    facts.fixes.push(DiagnosticFix {
                        label: "Ignorer la vérification du certificat TLS et réessayer".to_string(),
                        description: "Le serveur répond lorsque la validation stricte du certificat est désactivée (certificat auto-signé ou inspection HTTPS antivirus).".to_string(),
                        action: DiagnosticFixAction::ApplyOptions(relaxed_opts),
                    });
                }
            }
            (DiagnosticStatus::Fail, summary.clone())
        }
    };
    facts.current_probe = Some(current_outcome.clone());
    on_update(DiagnosticUpdate::StepCompleted(DiagnosticStep {
        id: "http_current",
        title: "6. Requête HTTP/TLS avec la configuration actuelle".to_string(),
        status: step6_status,
        duration_ms: Some(t0.elapsed().as_millis() as u64),
        summary: step6_summary,
        details: step6_details,
    }));

    // -------------------------------------------------------------------------
    // Step 7: Proxy bypass / Windows system proxy probe
    // -------------------------------------------------------------------------
    on_update(DiagnosticUpdate::StepStarted { id: "proxy_probe" });
    let t0 = Instant::now();
    let mut working_proxy_options: Option<XtreamConnectionOptions> = None;

    let step7 = if current_outcome.is_auth_ok() {
        DiagnosticStep {
            id: "proxy_probe",
            title: "7. Test de contournement / utilisation du proxy".to_string(),
            status: DiagnosticStatus::Skipped,
            duration_ms: Some(0),
            summary: "Non nécessaire (la connexion actuelle a réussi)".to_string(),
            details: String::new(),
        }
    } else {
        let mut logs = Vec::new();
        let mut any_tested = false;
        let mut found_working = false;

        // Probe A: Bypass proxy if env proxy is present OR custom proxy is active
        let should_test_bypass = (facts.proxy_info.has_active_env_proxy() && !active_options.bypass_proxy)
            || active_options.custom_proxy.is_some();
        if should_test_bypass {
            any_tested = true;
            let mut opts = active_options.clone();
            opts.bypass_proxy = true;
            opts.custom_proxy = None;
            let res = probe_xtream_endpoint(&creds, &opts, Duration::from_secs(8)).await;
            logs.push(format_probe_outcome_details("Test sans proxy (connexion directe)", &res));
            if res.is_xtream_reachable() {
                found_working = true;
                working_proxy_options = Some(opts.clone());
                facts.fixes.push(DiagnosticFix {
                    label: "Désactiver le proxy (connexion directe) et réessayer".to_string(),
                    description: "La connexion directe sans proxy atteint le serveur IPTV.".to_string(),
                    action: DiagnosticFixAction::ApplyOptions(opts),
                });
            }
        }

        // Probe B: Use Windows system proxy if enabled & not already used
        if let Some(win_proxy_url) = facts.proxy_info.windows_proxy_url.clone() {
            if active_options.custom_proxy.as_deref() != Some(win_proxy_url.as_str()) {
                any_tested = true;
                let mut opts = active_options.clone();
                opts.bypass_proxy = false;
                opts.custom_proxy = Some(win_proxy_url.clone());
                let res = probe_xtream_endpoint(&creds, &opts, Duration::from_secs(8)).await;
                logs.push(format_probe_outcome_details(
                    &format!("Test via le proxy système Windows ({win_proxy_url})"),
                    &res,
                ));
                if res.is_xtream_reachable() {
                    found_working = true;
                    if working_proxy_options.is_none() {
                        working_proxy_options = Some(opts.clone());
                    }
                    facts.fixes.push(DiagnosticFix {
                        label: format!("Utiliser le proxy Windows ({win_proxy_url}) et réessayer"),
                        description: "Le serveur IPTV est accessible via le proxy configuré dans Windows.".to_string(),
                        action: DiagnosticFixAction::ApplyOptions(opts),
                    });
                }
            }
        }

        if !any_tested {
            DiagnosticStep {
                id: "proxy_probe",
                title: "7. Test de contournement / utilisation du proxy".to_string(),
                status: DiagnosticStatus::Skipped,
                duration_ms: Some(0),
                summary: "Aucun proxy alternatif à tester ou contourner".to_string(),
                details: String::new(),
            }
        } else if found_working {
            DiagnosticStep {
                id: "proxy_probe",
                title: "7. Test de contournement / utilisation du proxy".to_string(),
                status: DiagnosticStatus::Pass,
                duration_ms: Some(t0.elapsed().as_millis() as u64),
                summary: "Solution proxy trouvée : le serveur répond avec le réglage alternatif !"
                    .to_string(),
                details: logs.join("\n\n"),
            }
        } else {
            DiagnosticStep {
                id: "proxy_probe",
                title: "7. Test de contournement / utilisation du proxy".to_string(),
                status: DiagnosticStatus::Warning,
                duration_ms: Some(t0.elapsed().as_millis() as u64),
                summary: "Les tests proxy alternatifs n'ont pas permis de débloquer la connexion"
                    .to_string(),
                details: logs.join("\n\n"),
            }
        }
    };
    on_update(DiagnosticUpdate::StepCompleted(step7));

    // -------------------------------------------------------------------------
    // Step 8: Alternative probes (HTTP <-> HTTPS scheme & User-Agent)
    // -------------------------------------------------------------------------
    on_update(DiagnosticUpdate::StepStarted { id: "alt_probes" });
    let t0 = Instant::now();

    let step8 = if current_outcome.is_auth_ok() {
        DiagnosticStep {
            id: "alt_probes",
            title: "8. Sondes alternatives (HTTP/HTTPS et User-Agent)".to_string(),
            status: DiagnosticStatus::Skipped,
            duration_ms: Some(0),
            summary: "Non nécessaire (la connexion actuelle a réussi)".to_string(),
            details: String::new(),
        }
    } else if !facts.dns_ok {
        DiagnosticStep {
            id: "alt_probes",
            title: "8. Sondes alternatives (HTTP/HTTPS et User-Agent)".to_string(),
            status: DiagnosticStatus::Skipped,
            duration_ms: Some(0),
            summary: "Ignoré car le nom de domaine n'a pas pu être résolu".to_string(),
            details: String::new(),
        }
    } else {
        let base_opts = working_proxy_options.unwrap_or_else(|| active_options.clone());
        let mut logs = Vec::new();
        let mut found_alt = false;

        // 8a. Alternative scheme probes (HTTP <-> HTTPS)
        for alt_base in build_alternate_base_urls(&creds.base_url) {
            let mut alt_creds = creds.clone();
            alt_creds.base_url = alt_base.clone();
            let res = probe_xtream_endpoint(&alt_creds, &base_opts, Duration::from_secs(7)).await;
            logs.push(format_probe_outcome_details(
                &format!("Sonde protocole alternatif ({alt_base})"),
                &res,
            ));
            if res.is_xtream_reachable() {
                found_alt = true;
                facts.fixes.push(DiagnosticFix {
                    label: format!("Utiliser « {alt_base} » et réessayer"),
                    description: "Le serveur répond correctement avec ce protocole/port alternatif."
                        .to_string(),
                    action: DiagnosticFixAction::ChangeBaseUrl {
                        new_base_url: alt_base,
                        options: base_opts.clone(),
                    },
                });
                break;
            }
        }

        // 8b. Alternative User-Agent probes (only meaningful if TCP succeeded or server answered HTTP)
        let should_test_ua = facts.tcp_ok
            || matches!(
                current_outcome,
                HttpProbeOutcome::HttpError { .. } | HttpProbeOutcome::NonJson { .. }
            );
        if should_test_ua && !current_outcome.is_xtream_reachable() {
            let candidate_uas = [
                ("IPTV Smarters", "IPTVSmartersPlayer"),
                (
                    "Navigateur Chrome",
                    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36",
                ),
                ("TiviMate", "TiviMate/4.7.0"),
            ];
            let current_ua = base_opts.effective_user_agent();
            for (ua_name, ua_value) in candidate_uas {
                if current_ua == ua_value {
                    continue;
                }
                let mut opts = base_opts.clone();
                opts.user_agent = Some(ua_value.to_string());
                let res = probe_xtream_endpoint(&creds, &opts, Duration::from_secs(7)).await;
                logs.push(format_probe_outcome_details(
                    &format!("Sonde User-Agent « {ua_name} »"),
                    &res,
                ));
                if res.is_xtream_reachable() {
                    found_alt = true;
                    facts.fixes.push(DiagnosticFix {
                        label: format!("Utiliser le User-Agent {ua_name} et réessayer"),
                        description: format!(
                            "Le serveur bloque le User-Agent actuel mais accepte « {ua_name} »."
                        ),
                        action: DiagnosticFixAction::ApplyOptions(opts),
                    });
                    break;
                }
            }
        }

        if logs.is_empty() {
            DiagnosticStep {
                id: "alt_probes",
                title: "8. Sondes alternatives (HTTP/HTTPS et User-Agent)".to_string(),
                status: DiagnosticStatus::Skipped,
                duration_ms: Some(t0.elapsed().as_millis() as u64),
                summary: "Aucune sonde alternative applicable (connexion TCP initiale impossible)"
                    .to_string(),
                details: String::new(),
            }
        } else if found_alt {
            DiagnosticStep {
                id: "alt_probes",
                title: "8. Sondes alternatives (HTTP/HTTPS et User-Agent)".to_string(),
                status: DiagnosticStatus::Pass,
                duration_ms: Some(t0.elapsed().as_millis() as u64),
                summary: "Une configuration alternative fonctionne !".to_string(),
                details: logs.join("\n\n"),
            }
        } else {
            DiagnosticStep {
                id: "alt_probes",
                title: "8. Sondes alternatives (HTTP/HTTPS et User-Agent)".to_string(),
                status: DiagnosticStatus::Warning,
                duration_ms: Some(t0.elapsed().as_millis() as u64),
                summary: "Aucune variante protocole ou User-Agent n'a permis d'obtenir une réponse valide"
                    .to_string(),
                details: logs.join("\n\n"),
            }
        }
    };
    on_update(DiagnosticUpdate::StepCompleted(step8));

    // -------------------------------------------------------------------------
    // Final synthesis
    // -------------------------------------------------------------------------
    let conclusion = synthesize_conclusion(&facts);
    on_update(DiagnosticUpdate::Finished(conclusion));
}

fn classify_resolved_ips(
    ips: &[IpAddr],
    host: &str,
    facts: &mut DiagFacts,
) -> (DiagnosticStatus, String) {
    let all_sinkhole = ips
        .iter()
        .all(|ip| ip.is_loopback() || ip.is_unspecified());
    if all_sinkhole {
        facts.dns_sinkhole = true;
        return (
            DiagnosticStatus::Fail,
            format!(
                "Le domaine « {host} » est redirigé vers {} (blocage DNS / fichier hosts / bloqueur)",
                ips[0]
            ),
        );
    }

    let any_private = ips.iter().any(is_private_ip);
    if any_private {
        facts.dns_private_ip = true;
        return (
            DiagnosticStatus::Warning,
            format!(
                "Le domaine « {host} » pointe vers une IP privée ({}) — possible blocage FAI ou portail captif",
                ips[0]
            ),
        );
    }

    let ip_preview = ips
        .iter()
        .take(3)
        .map(|ip| ip.to_string())
        .collect::<Vec<_>>()
        .join(", ");
    (
        DiagnosticStatus::Pass,
        format!("Résolution réussie : {ip_preview}"),
    )
}

fn is_private_ip(ip: &IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_private() || v4.is_link_local(),
        IpAddr::V6(v6) => (v6.segments()[0] & 0xfe00) == 0xfc00,
    }
}

async fn probe_public_tcp(target: &str) -> Result<u64, (String, Option<i32>)> {
    let start = Instant::now();
    match tokio::time::timeout(Duration::from_secs(4), TcpStream::connect(target)).await {
        Ok(Ok(_)) => Ok(start.elapsed().as_millis() as u64),
        Ok(Err(e)) => Err((e.to_string(), e.raw_os_error())),
        Err(_) => Err(("Timeout après 4 secondes".to_string(), Some(10060))),
    }
}

async fn probe_public_https(url: &str) -> Result<(u16, u64), (String, Option<i32>)> {
    let start = Instant::now();
    let opts = XtreamConnectionOptions {
        bypass_proxy: true,
        ..Default::default()
    };
    let client = build_reqwest_client(&opts, Duration::from_secs(4), Duration::from_secs(5))
        .map_err(|e| (e.to_string(), extract_os_error_code(&e)))?;

    match client.get(url).send().await {
        Ok(resp) => Ok((resp.status().as_u16(), start.elapsed().as_millis() as u64)),
        Err(e) => {
            let chain = collect_error_chain(&e).join(" -> ");
            Err((chain, extract_os_error_code(&e)))
        }
    }
}

async fn probe_xtream_endpoint(
    creds: &XtreamCredentials,
    options: &XtreamConnectionOptions,
    timeout: Duration,
) -> HttpProbeOutcome {
    let start = Instant::now();
    let url = creds.player_api_url(None, &[]);
    let client = match build_reqwest_client(options, timeout, timeout + Duration::from_secs(4)) {
        Ok(c) => c,
        Err(err) => {
            return HttpProbeOutcome::TransportError {
                summary: format_reqwest_error_summary_fr(&err),
                details: format_reqwest_error_details(&err, &url, options),
                is_tls: false,
                is_timeout: false,
                is_proxy: true,
                os_code: extract_os_error_code(&err),
                duration_ms: start.elapsed().as_millis() as u64,
            };
        }
    };

    let resp = match client.get(&url).send().await {
        Ok(r) => r,
        Err(err) => {
            let chain_lower = collect_error_chain(&err).join(" | ").to_lowercase();
            let is_tls = chain_lower.contains("tls")
                || chain_lower.contains("rustls")
                || chain_lower.contains("certificate")
                || chain_lower.contains("handshake")
                || chain_lower.contains("unknown issuer")
                || chain_lower.contains("invalid peer");
            let is_proxy = chain_lower.contains("proxy");
            return HttpProbeOutcome::TransportError {
                summary: format_reqwest_error_summary_fr(&err),
                details: format_reqwest_error_details(&err, &url, options),
                is_tls,
                is_timeout: err.is_timeout(),
                is_proxy,
                os_code: extract_os_error_code(&err),
                duration_ms: start.elapsed().as_millis() as u64,
            };
        }
    };

    let status = resp.status();
    let final_url = resp.url().to_string();
    let headers = summarize_interesting_headers(resp.headers());
    let has_cf_header = resp.headers().contains_key("cf-ray")
        || resp.headers().contains_key("cf-mitigated")
        || resp
            .headers()
            .get("server")
            .and_then(|v| v.to_str().ok())
            .map(|s| s.to_ascii_lowercase().contains("cloudflare"))
            .unwrap_or(false);

    let bytes = match resp.bytes().await {
        Ok(b) => b,
        Err(err) => {
            return HttpProbeOutcome::TransportError {
                summary: format_reqwest_error_summary_fr(&err),
                details: format_reqwest_error_details(&err, &final_url, options),
                is_tls: false,
                is_timeout: err.is_timeout(),
                is_proxy: false,
                os_code: extract_os_error_code(&err),
                duration_ms: start.elapsed().as_millis() as u64,
            };
        }
    };

    let duration_ms = start.elapsed().as_millis() as u64;
    let body_preview = preview_body(&bytes, 400);
    let body_lower = body_preview.to_lowercase();
    let is_html = body_lower.contains("<html") || body_lower.contains("<!doctype");
    let is_cloudflare = has_cf_header
        || body_lower.contains("cloudflare")
        || body_lower.contains("cf-browser-verification")
        || body_lower.contains("just a moment");

    if !status.is_success() {
        return HttpProbeOutcome::HttpError {
            status: status.as_u16(),
            reason: status.canonical_reason().unwrap_or("Erreur HTTP").to_string(),
            final_url,
            headers,
            body_preview,
            is_cloudflare,
            is_proxy_auth: status.as_u16() == 407,
            duration_ms,
        };
    }

    match serde_json::from_slice::<AuthResponse>(&bytes) {
        Ok(auth) => {
            let acc_status = if auth.user_info.status.trim().is_empty() {
                "inconnu".to_string()
            } else {
                auth.user_info.status
            };
            if auth.user_info.auth == 1 {
                HttpProbeOutcome::AuthOk {
                    status: status.as_u16(),
                    final_url,
                    account_status: acc_status,
                    headers,
                    duration_ms,
                }
            } else {
                HttpProbeOutcome::AuthRejected {
                    status: status.as_u16(),
                    final_url,
                    account_status: acc_status,
                    headers,
                    duration_ms,
                }
            }
        }
        Err(e) => HttpProbeOutcome::NonJson {
            status: status.as_u16(),
            final_url,
            headers,
            body_preview,
            is_html,
            is_cloudflare,
            serde_err: e.to_string(),
            duration_ms,
        },
    }
}

fn format_probe_outcome_details(title: &str, outcome: &HttpProbeOutcome) -> String {
    let mut lines = vec![format!("▸ {title}")];
    match outcome {
        HttpProbeOutcome::AuthOk {
            status,
            final_url,
            account_status,
            headers,
            duration_ms,
        } => {
            lines.push(format!("Résultat : SUCCÈS (HTTP {status}, {duration_ms} ms)"));
            lines.push(format!("Statut compte : {account_status}"));
            lines.push(format!("URL finale : {final_url}"));
            if !headers.is_empty() {
                lines.push(format!("En-têtes : {headers}"));
            }
        }
        HttpProbeOutcome::AuthRejected {
            status,
            final_url,
            account_status,
            headers,
            duration_ms,
        } => {
            lines.push(format!(
                "Résultat : SERVEUR OK mais authentification refusée (HTTP {status}, {duration_ms} ms)"
            ));
            lines.push(format!("Statut retourné : {account_status}"));
            lines.push(format!("URL finale : {final_url}"));
            if !headers.is_empty() {
                lines.push(format!("En-têtes : {headers}"));
            }
        }
        HttpProbeOutcome::HttpError {
            status,
            reason,
            final_url,
            headers,
            body_preview,
            duration_ms,
            ..
        } => {
            lines.push(format!(
                "Résultat : ERREUR HTTP {status} {reason} ({duration_ms} ms)"
            ));
            lines.push(format!("URL finale : {final_url}"));
            if !headers.is_empty() {
                lines.push(format!("En-têtes : {headers}"));
            }
            if !body_preview.is_empty() {
                lines.push(format!("Aperçu réponse : {body_preview}"));
            }
        }
        HttpProbeOutcome::NonJson {
            status,
            final_url,
            headers,
            body_preview,
            serde_err,
            duration_ms,
            ..
        } => {
            lines.push(format!(
                "Résultat : RÉPONSE NON-JSON (HTTP {status}, {duration_ms} ms)"
            ));
            lines.push(format!("URL finale : {final_url}"));
            if !headers.is_empty() {
                lines.push(format!("En-têtes : {headers}"));
            }
            lines.push(format!("Erreur JSON : {serde_err}"));
            if !body_preview.is_empty() {
                lines.push(format!("Aperçu réponse : {body_preview}"));
            }
        }
        HttpProbeOutcome::TransportError {
            summary,
            details,
            duration_ms,
            ..
        } => {
            lines.push(format!("Résultat : ÉCHEC ({duration_ms} ms) — {summary}"));
            lines.push(details.clone());
        }
    }
    lines.join("\n")
}

pub(crate) fn build_alternate_base_urls(base_url: &str) -> Vec<String> {
    let Ok(parsed) = Url::parse(base_url) else {
        return Vec::new();
    };
    let Some(host) = parsed.host_str() else {
        return Vec::new();
    };
    let mut alts = Vec::new();
    match parsed.scheme() {
        "https" => {
            if let Some(port) = parsed.port() {
                alts.push(format!("http://{host}:{port}"));
            }
            alts.push(format!("http://{host}"));
        }
        "http" => {
            alts.push(format!("https://{host}"));
            if let Some(port) = parsed.port() {
                if port != 80 && port != 443 {
                    alts.push(format!("https://{host}:{port}"));
                }
            }
        }
        _ => {}
    }
    alts.retain(|u| u != base_url);
    alts.dedup();
    alts
}

fn detect_proxy_environment() -> ProxyEnvironmentInfo {
    let mut info = ProxyEnvironmentInfo::default();
    const VARS: &[&str] = &[
        "HTTP_PROXY",
        "HTTPS_PROXY",
        "ALL_PROXY",
        "NO_PROXY",
        "http_proxy",
        "https_proxy",
        "all_proxy",
        "no_proxy",
    ];
    for var in VARS {
        if let Ok(val) = std::env::var(var) {
            if !val.trim().is_empty() {
                info.env_vars.push(((*var).to_string(), val));
            }
        }
    }

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;

        let output = std::process::Command::new("reg.exe")
            .args([
                "query",
                r"HKCU\Software\Microsoft\Windows\CurrentVersion\Internet Settings",
            ])
            .creation_flags(CREATE_NO_WINDOW)
            .output();

        match output {
            Ok(out) => {
                let text = String::from_utf8_lossy(&out.stdout);
                parse_windows_reg_proxy_output(&text, &mut info);
            }
            Err(e) => {
                info.windows_query_note = Some(format!("Impossible d'interroger reg.exe : {e}"));
            }
        }
    }

    info
}

fn parse_windows_reg_proxy_output(text: &str, info: &mut ProxyEnvironmentInfo) {
    for line in text.lines() {
        let trimmed = line.trim();
        let parts: Vec<&str> = trimmed.split_whitespace().collect();
        if parts.len() < 3 {
            continue;
        }
        let key = parts[0];
        let value = parts[2..].join(" ");
        if key.eq_ignore_ascii_case("ProxyEnable") {
            info.windows_proxy_enabled = value.eq_ignore_ascii_case("0x1") || value == "1";
        } else if key.eq_ignore_ascii_case("ProxyServer") {
            if !value.trim().is_empty() {
                info.windows_proxy_server_raw = Some(value.clone());
                info.windows_proxy_url = normalize_windows_proxy_server(&value);
            }
        } else if key.eq_ignore_ascii_case("AutoConfigURL") {
            if !value.trim().is_empty() {
                info.windows_auto_config_url = Some(value);
            }
        } else if key.eq_ignore_ascii_case("ProxyOverride") && !value.trim().is_empty() {
            info.windows_proxy_override = Some(value);
        }
    }
    if !info.windows_proxy_enabled {
        // Keep raw value visible in report, but don't propose using a disabled proxy
        info.windows_proxy_url = None;
    }
}

pub(crate) fn normalize_windows_proxy_server(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    // Windows ProxyServer can be "host:port" or "http=h1:p1;https=h2:p2;socks=h3:p3"
    let chosen = if trimmed.contains('=') {
        let mut http_entry = None;
        let mut https_entry = None;
        let mut first_entry = None;
        for part in trimmed.split(';') {
            if let Some((proto, addr)) = part.split_once('=') {
                let p = proto.trim().to_ascii_lowercase();
                let a = addr.trim();
                if a.is_empty() {
                    continue;
                }
                if first_entry.is_none() {
                    first_entry = Some(a.to_string());
                }
                if p == "http" {
                    http_entry = Some(a.to_string());
                } else if p == "https" {
                    https_entry = Some(a.to_string());
                }
            }
        }
        http_entry.or(https_entry).or(first_entry)?
    } else {
        trimmed.to_string()
    };

    if chosen.contains("://") {
        Some(chosen)
    } else {
        Some(format!("http://{chosen}"))
    }
}

fn synthesize_conclusion(facts: &DiagFacts) -> DiagnosticConclusion {
    // 1. Current configuration actually worked during diagnostics!
    if matches!(facts.current_probe, Some(HttpProbeOutcome::AuthOk { .. })) {
        return DiagnosticConclusion {
            severity: DiagnosticSeverity::Success,
            headline: "Le serveur IPTV est désormais joignable et répond correctement !".to_string(),
            likely_causes: vec![
                "L'erreur précédente était probablement temporaire (micro-coupure réseau, surcharge serveur ou délai momentané).".to_string(),
            ],
            recommendations: vec![
                "Fermez cet assistant et cliquez à nouveau sur « Se connecter et synchroniser ».".to_string(),
            ],
            fixes: Vec::new(),
        };
    }

    // 2. One or more automated 1-click fixes succeeded!
    if !facts.fixes.is_empty() {
        let mut causes = Vec::new();
        if facts.proxy_info.has_active_env_proxy() || facts.proxy_info.windows_proxy_enabled {
            causes.push("Un réglage proxy (Windows ou variables d'environnement) empêchait la requête par défaut.".to_string());
        }
        if matches!(
            facts.current_probe,
            Some(HttpProbeOutcome::TransportError { is_tls: true, .. })
        ) {
            causes.push("Le certificat TLS/SSL du serveur ou d'un antivirus (inspection HTTPS) a été rejeté.".to_string());
        }
        if matches!(
            facts.current_probe,
            Some(HttpProbeOutcome::HttpError { status: 403 | 406, .. })
                | Some(HttpProbeOutcome::NonJson { .. })
        ) {
            causes.push("Le fournisseur IPTV ou un pare-feu web (WAF/Cloudflare) filtre le User-Agent VLC ou le protocole utilisé.".to_string());
        }
        if causes.is_empty() {
            causes.push("La configuration réseau par défaut n'est pas acceptée par ce fournisseur ou ce réseau, mais une variante testée fonctionne.".to_string());
        }

        return DiagnosticConclusion {
            severity: DiagnosticSeverity::FixAvailable,
            headline: "Problème identifié : une solution automatique a été trouvée !".to_string(),
            likely_causes: causes,
            recommendations: vec![
                "Cliquez sur l'une des solutions automatiques ci-dessous pour l'appliquer et relancer la connexion immédiatement.".to_string(),
            ],
            fixes: facts.fixes.clone(),
        };
    }

    // 3. Server reachable, credentials rejected
    if let Some(HttpProbeOutcome::AuthRejected { account_status, .. }) = &facts.current_probe {
        return DiagnosticConclusion {
            severity: DiagnosticSeverity::Warning,
            headline: format!("Le serveur est joignable, mais le compte a été refusé (statut : {account_status})."),
            likely_causes: vec![
                "Le nom d'utilisateur ou le mot de passe est incorrect (vérifiez qu'il n'y a pas d'espace ou de caractère coupé).".to_string(),
                "L'abonnement IPTV est peut-être expiré, suspendu ou bloqué par le fournisseur.".to_string(),
            ],
            recommendations: vec![
                "Vérifiez vos identifiants ou contactez votre fournisseur IPTV pour confirmer l'état de l'abonnement.".to_string(),
            ],
            fixes: Vec::new(),
        };
    }

    // 4. Local firewall / no internet at all
    if (!facts.internet_tcp_ok && !facts.internet_http_ok)
        || facts.internet_os_code == Some(10013)
        || facts.tcp_os_code == Some(10013)
    {
        let mut causes = vec![
            "Le Pare-feu Windows Defender ou un antivirus/pare-feu tiers (Avast, Bitdefender, Kaspersky, Norton, ESET...) bloque l'accès réseau de iptv-player.exe.".to_string(),
        ];
        if facts.internet_os_code != Some(10013) && facts.tcp_os_code != Some(10013) {
            causes.push("L'ordinateur n'est pas connecté à Internet ou nécessite un proxy d'entreprise (script PAC).".to_string());
        }
        if facts.proxy_info.windows_auto_config_url.is_some() {
            causes.push("Un script PAC Windows est configuré : l'accès direct est peut-être interdit sur ce réseau.".to_string());
        }
        return DiagnosticConclusion {
            severity: DiagnosticSeverity::Critical,
            headline: "L'application n'a pas accès à Internet (pare-feu, antivirus ou connexion coupée).".to_string(),
            likely_causes: causes,
            recommendations: vec![
                "Autorisez iptv-player.exe dans le Pare-feu Windows Defender et dans votre antivirus.".to_string(),
                "Vérifiez que votre connexion Wi-Fi / Ethernet fonctionne dans votre navigateur.".to_string(),
                "Copiez le rapport complet et envoyez-le pour analyse si le problème persiste.".to_string(),
            ],
            fixes: Vec::new(),
        };
    }

    // 5. DNS failure or sinkhole
    if !facts.dns_ok || facts.dns_sinkhole {
        let headline = if facts.dns_sinkhole {
            format!("Le domaine « {} » est bloqué par le DNS (redirection locale/nulle).", facts.host)
        } else {
            format!("Impossible de trouver le serveur « {} » (échec DNS).", facts.host)
        };
        return DiagnosticConclusion {
            severity: DiagnosticSeverity::Critical,
            headline,
            likely_causes: vec![
                "Votre fournisseur d'accès Internet (FAI : Orange, Free, SFR, Bouygues, etc.) bloque peut-être ce domaine IPTV au niveau DNS.".to_string(),
                "Le nom de domaine dans l'URL contient une faute de frappe ou a expiré chez le fournisseur IPTV.".to_string(),
                "Un bloqueur DNS (Pi-hole, AdGuard, NextDNS, antivirus) ou le fichier hosts bloque ce domaine.".to_string(),
            ],
            recommendations: vec![
                "Essayez de changer les serveurs DNS de Windows vers Cloudflare (1.1.1.1) ou Google (8.8.8.8).".to_string(),
                "Testez avec un VPN ou en partage de connexion 4G/5G pour vérifier s'il s'agit d'un blocage FAI.".to_string(),
                "Vérifiez l'orthographe exacte de l'URL fournie par votre fournisseur.".to_string(),
            ],
            fixes: Vec::new(),
        };
    }

    // 6. DNS OK, but raw TCP connection failed
    if !facts.tcp_ok {
        let (headline, specific_cause) = match facts.tcp_os_code {
            Some(10061) => (
                format!("Connexion refusée par le serveur sur le port {}.", facts.port),
                format!("Le serveur répond mais aucun service n'écoute sur le port {} (port incorrect ou serveur en maintenance).", facts.port),
            ),
            Some(10054) => (
                format!("Connexion TCP coupée/réinitialisée vers le port {}.", facts.port),
                "Un pare-feu réseau, antivirus ou filtrage FAI (DPI) coupe activement la connexion.".to_string(),
            ),
            _ => (
                format!("Impossible de joindre le port {} du serveur IPTV (timeout).", facts.port),
                format!("Le port {} est bloqué par un pare-feu/routeur (réseau d'entreprise, box FAI), filtré par le FAI, ou le serveur IPTV est hors ligne.", facts.port),
            ),
        };
        let mut recs = vec![
            "Testez depuis un autre réseau (partage 4G/5G) ou avec un VPN pour confirmer si votre box/FAI bloque ce serveur ou ce port.".to_string(),
            "Vérifiez que votre antivirus ou pare-feu n'interdit pas les connexions sortantes sur des ports non standards.".to_string(),
            "Vérifiez que l'URL du fournisseur et le numéro de port sont toujours d'actualité.".to_string(),
        ];
        if facts.proxy_info.windows_auto_config_url.is_some() {
            recs.insert(
                0,
                "Un script proxy PAC Windows est détecté : ce réseau exige peut-être un proxy HTTP pour sortir.".to_string(),
            );
        }
        return DiagnosticConclusion {
            severity: DiagnosticSeverity::Critical,
            headline,
            likely_causes: vec![specific_cause],
            recommendations: recs,
            fixes: Vec::new(),
        };
    }

    // 7. TCP succeeded, analyze HTTP/TLS failure
    match &facts.current_probe {
        Some(HttpProbeOutcome::HttpError {
            is_proxy_auth: true,
            ..
        }) => DiagnosticConclusion {
            severity: DiagnosticSeverity::Critical,
            headline: "Le proxy réseau exige une authentification (HTTP 407).".to_string(),
            likely_causes: vec![
                "Un proxy d'entreprise ou local demande un identifiant/mot de passe.".to_string(),
            ],
            recommendations: vec![
                "Connectez-vous depuis un réseau sans proxy authentifié ou vérifiez vos variables HTTP_PROXY / HTTPS_PROXY.".to_string(),
            ],
            fixes: Vec::new(),
        },
        Some(HttpProbeOutcome::HttpError {
            status,
            is_cloudflare: true,
            ..
        })
        | Some(HttpProbeOutcome::NonJson {
            status,
            is_cloudflare: true,
            ..
        }) => DiagnosticConclusion {
            severity: DiagnosticSeverity::Critical,
            headline: format!("Requête bloquée par Cloudflare / WAF (HTTP {status})."),
            likely_causes: vec![
                "Le serveur IPTV utilise une protection Cloudflare/anti-bot qui rejette votre adresse IP ou la requête API.".to_string(),
                "Votre fournisseur IPTV bloque peut-être votre pays ou votre VPN.".to_string(),
            ],
            recommendations: vec![
                "Si vous utilisez un VPN, essayez de le désactiver ou de changer de pays (ou inversement d'en activer un).".to_string(),
                "Copiez le rapport ci-dessous (en-têtes cf-ray inclus) pour analyse.".to_string(),
            ],
            fixes: Vec::new(),
        },
        Some(HttpProbeOutcome::HttpError { status, .. }) => DiagnosticConclusion {
            severity: DiagnosticSeverity::Critical,
            headline: format!("Le serveur IPTV a répondu avec une erreur HTTP {status}."),
            likely_causes: vec![
                match *status {
                    401 | 403 => "Accès interdit par le serveur (IP bloquée, géoblocage, ou protection anti-VPN/WAF).".to_string(),
                    404 => "Endpoint player_api.php introuvable : l'URL saisie ne semble pas être un serveur Xtream Codes.".to_string(),
                    451 => "Contenu bloqué pour raisons légales (blocage FAI / filtrage gouvernemental).".to_string(),
                    500..=599 => "Erreur interne côté serveur IPTV (panne ou maintenance chez le fournisseur).".to_string(),
                    _ => format!("Le serveur distant a renvoyé le code HTTP {status}."),
                },
            ],
            recommendations: vec![
                "Consultez l'aperçu de réponse dans l'étape 6 pour voir le message exact du serveur.".to_string(),
                "Si l'erreur est 403/451, testez avec un VPN ou depuis un autre réseau.".to_string(),
                "Copiez le rapport complet pour faciliter le diagnostic.".to_string(),
            ],
            fixes: Vec::new(),
        },
        Some(HttpProbeOutcome::NonJson { is_html: true, .. }) => DiagnosticConclusion {
            severity: DiagnosticSeverity::Critical,
            headline: "Le serveur a renvoyé une page HTML au lieu de l'API IPTV (JSON).".to_string(),
            likely_causes: vec![
                "Un portail captif Wi-Fi (hôtel, entreprise), un antivirus ou une page de blocage FAI intercepte la requête HTTP.".to_string(),
                "L'URL saisie ne pointe pas vers une API Xtream Codes valide.".to_string(),
            ],
            recommendations: vec![
                "Lisez l'aperçu HTML dans l'étape 6 : il indique généralement le nom du portail, antivirus ou FAI qui bloque.".to_string(),
                "Vérifiez si une page de connexion Wi-Fi doit être validée dans votre navigateur.".to_string(),
            ],
            fixes: Vec::new(),
        },
        Some(HttpProbeOutcome::TransportError { is_proxy: true, .. }) => DiagnosticConclusion {
            severity: DiagnosticSeverity::Critical,
            headline: "Échec de la connexion via le proxy configuré.".to_string(),
            likely_causes: vec![
                "Le serveur proxy configuré dans les variables d'environnement ou dans l'application est inaccessible ou rejette la connexion.".to_string(),
            ],
            recommendations: vec![
                "Vérifiez vos variables d'environnement HTTP_PROXY / HTTPS_PROXY / ALL_PROXY.".to_string(),
                "Cliquez sur « Réinitialiser options » si un proxy manuel a été activé, ou testez depuis un autre réseau.".to_string(),
            ],
            fixes: Vec::new(),
        },
        Some(HttpProbeOutcome::TransportError { is_tls: true, .. }) => DiagnosticConclusion {
            severity: DiagnosticSeverity::Critical,
            headline: "Échec de la négociation sécurisée TLS/HTTPS.".to_string(),
            likely_causes: vec![
                "Le serveur n'accepte pas HTTPS sur ce port, ou son certificat SSL est invalide/expiré.".to_string(),
                "Un antivirus ou pare-feu effectue une inspection HTTPS (MITM) qui rompt la connexion.".to_string(),
            ],
            recommendations: vec![
                "Vérifiez si votre fournisseur utilise http:// au lieu de https://.".to_string(),
                "Essayez de désactiver temporairement l'analyse HTTPS/Web de votre antivirus pour tester.".to_string(),
            ],
            fixes: Vec::new(),
        },
        Some(HttpProbeOutcome::TransportError {
            is_timeout,
            os_code,
            ..
        }) => {
            let headline = if *is_timeout {
                "La connexion TCP réussit, mais le serveur met trop de temps à répondre en HTTP (timeout)."
                    .to_string()
            } else if let Some(code) = os_code {
                format!(
                    "La connexion TCP réussit, mais la requête HTTP échoue (erreur système {code})."
                )
            } else {
                "La connexion TCP réussit, mais la requête HTTP vers le serveur IPTV échoue."
                    .to_string()
            };
            DiagnosticConclusion {
                severity: DiagnosticSeverity::Critical,
                headline,
                likely_causes: vec![
                    "Un pare-feu applicatif, un proxy, un antivirus (agent Web) ou un filtrage FAI (DPI) coupe ou bloque la requête HTTP après l'ouverture TCP.".to_string(),
                    "Le serveur IPTV ferme la connexion sans répondre ou est surchargé.".to_string(),
                ],
                recommendations: vec![
                    "Désactivez temporairement l'agent Web / bouclier réseau de votre antivirus pour tester.".to_string(),
                    "Essayez via un VPN ou en partage de connexion 4G/5G.".to_string(),
                    "Cliquez sur « Copier le rapport » et transmettez-le pour un diagnostic approfondi.".to_string(),
                ],
                fixes: Vec::new(),
            }
        }
        _ => DiagnosticConclusion {
            severity: DiagnosticSeverity::Critical,
            headline: "La connexion TCP réussit, mais la requête HTTP vers le serveur IPTV échoue."
                .to_string(),
            likely_causes: vec![
                "Un pare-feu applicatif, un proxy, un antivirus (agent Web) ou un filtrage FAI (DPI) coupe la requête HTTP après l'ouverture TCP.".to_string(),
                "Le serveur IPTV ferme la connexion sans répondre ou met trop de temps à répondre.".to_string(),
            ],
            recommendations: vec![
                "Désactivez temporairement l'agent Web / bouclier réseau de votre antivirus pour tester.".to_string(),
                "Essayez via un VPN ou en partage de connexion 4G/5G.".to_string(),
                "Cliquez sur « Copier le rapport » et transmettez-le pour un diagnostic approfondi.".to_string(),
            ],
            fixes: Vec::new(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_windows_registry_proxy_entries() {
        let sample = r"
HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\Internet Settings
    ProxyEnable    REG_DWORD    0x1
    ProxyServer    REG_SZ    http=127.0.0.1:8888;https=127.0.0.1:8443
    ProxyOverride    REG_SZ    localhost;127.*;<local>
    AutoConfigURL    REG_SZ    http://proxy.corp.local/wpad.dat
";
        let mut info = ProxyEnvironmentInfo::default();
        parse_windows_reg_proxy_output(sample, &mut info);
        assert!(info.windows_proxy_enabled);
        assert_eq!(
            info.windows_proxy_url.as_deref(),
            Some("http://127.0.0.1:8888")
        );
        assert_eq!(
            info.windows_auto_config_url.as_deref(),
            Some("http://proxy.corp.local/wpad.dat")
        );
    }

    #[test]
    fn disabled_windows_proxy_does_not_expose_proxy_url() {
        let sample = r"
    ProxyEnable    REG_DWORD    0x0
    ProxyServer    REG_SZ    192.168.1.5:3128
";
        let mut info = ProxyEnvironmentInfo::default();
        parse_windows_reg_proxy_output(sample, &mut info);
        assert!(!info.windows_proxy_enabled);
        assert_eq!(
            info.windows_proxy_server_raw.as_deref(),
            Some("192.168.1.5:3128")
        );
        assert!(info.windows_proxy_url.is_none());
    }

    #[test]
    fn builds_alternate_base_urls_for_both_schemes() {
        assert_eq!(
            build_alternate_base_urls("https://panel.example.com:2082"),
            vec![
                "http://panel.example.com:2082".to_string(),
                "http://panel.example.com".to_string(),
            ]
        );
        assert_eq!(
            build_alternate_base_urls("http://panel.example.com:2082"),
            vec![
                "https://panel.example.com".to_string(),
                "https://panel.example.com:2082".to_string(),
            ]
        );
    }

    #[test]
    fn report_plain_text_contains_unmasked_url_and_steps() {
        let creds = XtreamCredentials {
            base_url: "http://iptv.test:8080".to_string(),
            username: "alice".to_string(),
            password: "secret_password".to_string(),
        };
        let mut report = DiagnosticReport::new_initial(
            &creds,
            XtreamConnectionOptions::default(),
            Some("Erreur brute".to_string()),
            "0.1.1",
        );
        report.apply_update(DiagnosticUpdate::StepCompleted(DiagnosticStep {
            id: "dns",
            title: "4. Résolution DNS du serveur IPTV".to_string(),
            status: DiagnosticStatus::Fail,
            duration_ms: Some(42),
            summary: "Échec DNS".to_string(),
            details: "WSAHOST_NOT_FOUND".to_string(),
        }));
        let txt = report.format_plain_text();
        assert!(txt.contains("username=alice&password=secret_password"));
        assert!(txt.contains("Erreur brute"));
        assert!(txt.contains("WSAHOST_NOT_FOUND"));
    }

    #[test]
    fn synthesize_detects_firewall_os_error_10013() {
        let facts = DiagFacts {
            host: "panel.test".to_string(),
            port: 8080,
            internet_tcp_ok: false,
            internet_http_ok: false,
            internet_os_code: Some(10013),
            ..Default::default()
        };
        let conclusion = synthesize_conclusion(&facts);
        assert_eq!(conclusion.severity, DiagnosticSeverity::Critical);
        assert!(conclusion.headline.contains("pare-feu"));
    }

    #[tokio::test]
    async fn end_to_end_local_server_detects_user_agent_block_and_proposes_fix() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            // Serve up to 6 probe requests
            for _ in 0..6 {
                let Ok((mut sock, _)) =
                    tokio::time::timeout(Duration::from_secs(5), listener.accept()).await.unwrap_or(Err(std::io::Error::new(std::io::ErrorKind::TimedOut, "timeout")))
                else {
                    break;
                };
                tokio::spawn(async move {
                    let mut buf = [0u8; 2048];
                    let n = sock.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]);
                    if req.contains("IPTVSmartersPlayer") {
                        let body = r#"{"user_info":{"username":"demo","status":"Active","auth":1,"exp_date":"1893456000","max_connections":"1","allowed_output_formats":["ts"]}}"#;
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                            body.len(),
                            body
                        );
                        let _ = sock.write_all(resp.as_bytes()).await;
                    } else {
                        let body = "Blocked VLC User-Agent";
                        let resp = format!(
                            "HTTP/1.1 403 Forbidden\r\nServer: cloudflare\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                            body.len(),
                            body
                        );
                        let _ = sock.write_all(resp.as_bytes()).await;
                    }
                });
            }
        });

        let creds = XtreamCredentials {
            base_url: format!("http://127.0.0.1:{}", addr.port()),
            username: "demo".to_string(),
            password: "pw".to_string(),
        };

        let report = std::sync::Arc::new(std::sync::Mutex::new(DiagnosticReport::new_initial(
            &creds,
            XtreamConnectionOptions::default(),
            None,
            "0.1.1",
        )));
        let rep_clone = report.clone();
        run_diagnostics(creds, XtreamConnectionOptions::default(), move |upd| {
            rep_clone.lock().unwrap().apply_update(upd);
        })
        .await;

        server.abort();

        let final_report = report.lock().unwrap();
        assert!(final_report.finished);
        let conclusion = final_report.conclusion.as_ref().expect("conclusion");
        assert_eq!(conclusion.severity, DiagnosticSeverity::FixAvailable);
        assert!(
            conclusion.fixes.iter().any(|f| matches!(
                &f.action,
                DiagnosticFixAction::ApplyOptions(opts)
                    if opts.user_agent.as_deref() == Some("IPTVSmartersPlayer")
            )),
            "Expected 1-click User-Agent fix, got: {:?}",
            conclusion.fixes
        );
    }
}
