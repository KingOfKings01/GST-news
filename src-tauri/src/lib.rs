use chromiumoxide::browser::{Browser, BrowserConfig};
use futures::StreamExt;
use lettre::transport::smtp::authentication::Credentials;
use lettre::{Message, AsyncSmtpTransport, Tokio1Executor, AsyncTransport};
use lettre::message::{header::ContentType, Attachment, MultiPart, SinglePart};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::time::Duration;
use std::sync::{Arc, Mutex};
use chrono::Local;
use tauri::Manager;

// --- EMAIL GLOBAL CONFIGURATIONS ---
const SMTP_SERVER: &str = "smtp.gmail.com";
const SMTP_PORT: u16 = 587;
const RECIPIENT_EMAIL: &str = "shabanamulla@cnkindia.com";

#[derive(Serialize, Deserialize, Clone, Debug)]
struct AdvisoryItem {
    title: String,
    date: String,
    category: String,
    html_content: String,
    pdf_folder: String,
    downloaded_pdfs: Vec<String>,
    #[serde(default)]
    sent: bool,
}

#[derive(Serialize, Deserialize, Debug, Default)]
struct TrackingState {
    processed_advisories: HashMap<String, AdvisoryItem>,
}

impl TrackingState {
    fn load() -> Self {
        let path = get_metadata_path();
        if path.exists() {
            if let Ok(content) = fs::read_to_string(path) {
                if let Ok(state) = serde_json::from_str::<TrackingState>(&content) {
                    return state;
                }
            }
        }
        TrackingState::default()
    }
    fn save(&self) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        let path = get_metadata_path();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let serialized = serde_json::to_string_pretty(self)?;
        fs::write(path, serialized)?;
        Ok(())
    }
}

#[derive(Serialize, Deserialize, Debug, Clone)]
struct AppConfig {
    email_enabled: bool,
    auto_start: bool,
    last_run_date: Option<String>,
    prompt_template: Option<String>,
    recipient_email: Option<String>,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            email_enabled: true,
            auto_start: false,
            last_run_date: None,
            prompt_template: Some(get_default_prompt()),
            recipient_email: None,
        }
    }
}

fn get_default_prompt() -> String {
    "You are assisting in sending a formal newsletter/email notification for a new GST Advisory.\n\n\
     Here is the model template format of the email you should draft:\n\
     ```\n\
     {template}\n\
     ```\n\n\
     Use the following metadata and content from the advisory to write a professional email in the exact structure/tone of the template above. \n\
     Generate only the body content of the email, keeping the structure (Dear Sir/Madam, Preliminary analysis, Key changes, Recommended actions, Regards... GST Case Laws Team) EXACTLY as shown in the template above, but make the summary details accurate to the advisory content below.\n\n\
     Advisory Title: {title}\n\
     Advisory Date: {date}\n\
     Advisory Category: {category}\n\
     Advisory Brief Text/HTML: {html_content}\n\n\
     Advisory PDF Full Text:\n\
     {pdf_text}\n\n\
     Draft the email body matching the template format. Do not add markdown backticks wrapper around the email itself (unless formatting lists/bold), just provide the clean text.".to_string()
}

fn get_base_path() -> std::path::PathBuf {
    if let Ok(exe_path) = std::env::current_exe() {
        let mut base = exe_path.clone();
        for _ in 0..5 {
            base.pop();
            if base.join(".env").exists() {
                return base;
            }
        }
        if let Some(parent) = exe_path.parent() {
            return parent.to_path_buf();
        }
    }
    Path::new("E:/Data/code master/GST_News").to_path_buf()
}

fn get_metadata_path() -> std::path::PathBuf {
    get_base_path().join("storage/metadata.json")
}

fn get_config_path() -> std::path::PathBuf {
    get_base_path().join("storage/config.json")
}

fn get_downloads_base() -> std::path::PathBuf {
    get_base_path().join("storage/downloads")
}

fn load_config() -> AppConfig {
    let path = get_config_path();
    if path.exists() {
        if let Ok(content) = fs::read_to_string(path) {
            if let Ok(mut config) = serde_json::from_str::<AppConfig>(&content) {
                if config.prompt_template.is_none() {
                    config.prompt_template = Some(get_default_prompt());
                }
                return config;
            }
        }
    }
    AppConfig::default()
}

fn save_config(config: &AppConfig) {
    let path = get_config_path();
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(serialized) = serde_json::to_string_pretty(config) {
        let _ = fs::write(path, serialized);
    }
}

fn generate_id(title: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(title.as_bytes());
    let result = hasher.finalize();
    format!("{:x}", result)[..12].to_string()
}

fn load_env_vars() -> HashMap<String, String> {
    let mut vars = HashMap::new();
    
    let paths_to_try = vec![
        get_base_path().join(".env"),
        Path::new(".env").to_path_buf(),
        std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.join(".env")))
            .unwrap_or_default(),
        Path::new("E:/Data/code master/GST_News/.env").to_path_buf(),
    ];

    println!("Checking for .env file in paths:");
    for path in paths_to_try {
        println!("  - {:?}", path);
        if path.exists() && path.is_file() {
            println!("    Found .env at {:?}", path);
            match fs::read_to_string(&path) {
                Ok(content) => {
                    for line in content.lines() {
                        let line = line.trim();
                        if line.is_empty() || line.starts_with('#') {
                            continue;
                        }
                        if let Some((key, val)) = line.split_once('=') {
                            let val_clean = val.trim().trim_matches('"').trim_matches('\'');
                            vars.insert(key.trim().to_string(), val_clean.to_string());
                        }
                    }
                    println!("    Parsed keys: {:?}", vars.keys().collect::<Vec<&String>>());
                    break;
                }
                Err(e) => {
                    println!("    Failed to read .env: {}", e);
                }
            }
        }
    }

    // Also populate with system environment variables
    for (k, v) in std::env::vars() {
        vars.insert(k, v);
    }

    vars
}

fn extract_pdf_text<P: AsRef<Path>>(path: P) -> Result<String, Box<dyn std::error::Error + Send + Sync>> {
    let text = pdf_extract::extract_text(path)?;
    Ok(text)
}

async fn generate_summary_with_gemini(
    api_key: &str,
    title: &str,
    date: &str,
    category: &str,
    html_content: &str,
    pdf_text: &str,
    custom_prompt: &str,
) -> Result<String, Box<dyn std::error::Error + Send + Sync>> {
    let client = reqwest::Client::new();
    let url = format!(
        "https://generativelanguage.googleapis.com/v1beta/models/gemini-2.5-flash:generateContent?key={}",
        api_key
    );

    let template_path = get_base_path().join("email_format.md");
    let template = fs::read_to_string(template_path).unwrap_or_default();

    // Replace the parameters inside the custom prompt template
    let prompt = custom_prompt
        .replace("{template}", &template)
        .replace("{title}", title)
        .replace("{date}", date)
        .replace("{category}", category)
        .replace("{html_content}", html_content)
        .replace("{pdf_text}", pdf_text);

    let payload = serde_json::json!({
        "contents": [{
            "parts": [{
                "text": prompt
            }]
        }]
    });

    let resp = client.post(&url)
        .json(&payload)
        .send()
        .await?;

    let json_resp: serde_json::Value = resp.json().await?;
    
    if let Some(text) = json_resp["candidates"][0]["content"]["parts"][0]["text"].as_str() {
        Ok(text.to_string())
    } else {
        Err(format!("Failed to parse Gemini response: {:?}", json_resp).into())
    }
}

async fn send_advisory_email(
    item: &AdvisoryItem,
    summary: &str,
    sender_email: &str,
    sender_password: &str,
    recipient_email: &str,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    println!("📧 Preparing email dispatch for: \"{}\"...", item.title);
    let email_html_body = format!(
        r#"
        <html>
        <body style="font-family: Arial, sans-serif; line-height: 1.6; color: #333; white-space: pre-wrap;">
            {}
        </body>
        </html>
        "#,
        summary.replace("\n", "<br>")
    );

    let content_type = ContentType::parse("text/html; charset=utf-8")?;

    let mut mbox = MultiPart::mixed().singlepart(
        SinglePart::builder()
            .header(content_type)
            .body(email_html_body),
    );

    for pdf_name in &item.downloaded_pdfs {
        let full_pdf_path = format!("{}/{}", item.pdf_folder, pdf_name);
        if Path::new(&full_pdf_path).exists() {
            if let Ok(file_bytes) = fs::read(&full_pdf_path) {
                let mime_type = if pdf_name.ends_with(".html") {
                    "text/html; charset=utf-8"
                } else {
                    "application/pdf"
                };
                let attachment = Attachment::new(pdf_name.clone())
                    .body(file_bytes, ContentType::parse(mime_type)?);
                mbox = mbox.singlepart(attachment);
                println!("   📎 Attached file: {}", pdf_name);
            }
        }
    }

    let email = Message::builder()
        .from(sender_email.parse()?)
        .to(recipient_email.parse()?)
        .subject(format!("GST Alert: {}", item.title))
        .multipart(mbox)?;

    let creds = Credentials::new(sender_email.to_string(), sender_password.to_string());
    let mailer: AsyncSmtpTransport<Tokio1Executor> = AsyncSmtpTransport::<Tokio1Executor>::starttls_relay(SMTP_SERVER)?
        .port(SMTP_PORT)
        .credentials(creds)
        .build();

    mailer.send(email).await?;
    println!("🚀 Email delivered successfully to {}!", recipient_email);
    Ok(())
}

async fn is_site_down(page: &chromiumoxide::Page) -> Result<bool, Box<dyn std::error::Error + Send + Sync>> {
    if let Ok(body_val) = page.evaluate("document.body.innerText").await {
        if let Ok(body_text) = body_val.into_value::<String>() {
            let text_lower = body_text.to_lowercase();
            if text_lower.contains("scheduled downtime") 
                || text_lower.contains("under maintenance") 
                || text_lower.contains("kindly come back later")
            {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

fn set_startup(enable: bool) {
    let current_exe = std::env::current_exe().unwrap_or_default();
    let exe_str = current_exe.to_string_lossy().to_string();
    if exe_str.is_empty() { return; }

    if enable {
        let _ = std::process::Command::new("reg")
            .args(&[
                "add",
                "HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Run",
                "/v",
                "GST_News",
                "/t",
                "REG_SZ",
                "/d",
                &exe_str,
                "/f"
            ])
            .output();
    } else {
        let _ = std::process::Command::new("reg")
            .args(&[
                "delete",
                "HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Run",
                "/v",
                "GST_News",
                "/f"
            ])
            .output();
    }
}

async fn run_scraping_internal(
    config_state: Arc<Mutex<AppConfig>>,
    _status_state: Arc<Mutex<String>>,
    env_vars: Arc<HashMap<String, String>>,
) -> Result<String, Box<dyn std::error::Error + Send + Sync>> {
    let (email_enabled, prompt_template, recipient_email) = {
        let s = config_state.lock().unwrap();
        let rec = s.recipient_email.clone().unwrap_or_else(|| RECIPIENT_EMAIL.to_string());
        (s.email_enabled, s.prompt_template.clone().unwrap_or_else(get_default_prompt), rec)
    };

    let gemini_key = env_vars.get("GEMINI").ok_or("GEMINI key not found in .env. Please check the .env file in the workspace directory.")?;
    let sender_email = env_vars.get("EMAIL").ok_or("EMAIL not found in .env")?;
    let sender_password = env_vars.get("PASSWORD").ok_or("PASSWORD not found in .env")?;

    let mut tracking = TrackingState::load();
    fs::create_dir_all(get_downloads_base())?;

    let config = BrowserConfig::builder()
        .with_head() 
        .arg("--disable-blink-features=AutomationControlled")
        .build()?;

    let (mut browser, mut handler) = Browser::launch(config).await?;
    tauri::async_runtime::spawn(async move {
        while let Some(h) = handler.next().await {
            let _ = h;
        }
    });

    println!("Navigating to Advisory Page...");
    let page = browser.new_page("https://services.gst.gov.in/services/advisory/advisoryandreleases").await?;
    page.wait_for_navigation().await?;
    tokio::time::sleep(Duration::from_secs(4)).await; 

    if is_site_down(&page).await? {
        browser.close().await?;
        return Err("GST Website is currently down for scheduled maintenance!".into());
    }

    let client = reqwest::Client::new();
    let mut current_page_num = 1;
    let mut new_advisories_found = Vec::new();

    loop {
        println!("\n--- Processing Page {} ---", current_page_num);
        let news_items = page.find_elements("li.news-item--container").await?;
        println!("Found {} news entries on this page.", news_items.len());

        for item in news_items {
            let header_el = item.find_element("h3.news-item--header").await;
            let date_el = item.find_element("p.news-item--date").await;
            let tag_el = item.find_element("button.tag-btn").await;
            let text_el = item.find_element("p.news-item--brieftext").await;

            if let (Ok(h), Ok(d), Ok(t)) = (header_el, date_el, tag_el) {
                let title = h.inner_text().await?.unwrap_or_default().trim().to_string();
                let date = d.inner_text().await?.unwrap_or_default().trim().to_string();
                let category = t.inner_text().await?.unwrap_or_default().trim().to_string();
                
                let mut html_content = String::new();
                let mut pdf_links_to_download = Vec::new();

                if let Ok(txt_el) = text_el {
                    if let Ok(Some(js_html)) = txt_el.inner_html().await {
                        html_content = js_html.trim().to_string();
                    }

                    let inner_links = txt_el.find_elements("a").await.unwrap_or_default();
                    for link in inner_links {
                        if let Ok(Some(href)) = link.attribute("href").await {
                            if href.to_lowercase().contains(".pdf") {
                                pdf_links_to_download.push(href.trim().to_string());
                            }
                        }
                    }

                    if pdf_links_to_download.is_empty() {
                        if let Ok(Some(plain_text)) = txt_el.inner_text().await {
                            for word in plain_text.split_whitespace() {
                                if word.to_lowercase().contains("http") && word.to_lowercase().contains(".pdf") {
                                    let clean_url = word.trim_matches(|c| c == '(' || c == ')' || c == '[' || c == ']');
                                    pdf_links_to_download.push(clean_url.to_string());
                                }
                            }
                        }
                    }
                }

                if title.is_empty() { continue; }

                let unique_id = generate_id(&title);

                if tracking.processed_advisories.contains_key(&unique_id) {
                    println!("⏩ Skipping: [{}] already processed.", title);
                    continue;
                }

                println!("\n🆕 Found New Entry: \"{}\"", title);
                let folder_name = format!("{}/news_{}", get_downloads_base().to_string_lossy(), unique_id);
                fs::create_dir_all(&folder_name)?;

                let mut downloaded_files = Vec::new();
                pdf_links_to_download.dedup();

                for pdf_url in pdf_links_to_download {
                    let file_name = pdf_url.split('/').last().unwrap_or("document.pdf").to_string();
                    let dest_path = format!("{}/{}", folder_name, file_name);

                    println!("   📥 Fetching PDF: {}", file_name);
                    if let Ok(res) = client.get(&pdf_url).send().await {
                        if let Ok(bytes) = res.bytes().await {
                            if fs::write(&dest_path, bytes).is_ok() {
                                downloaded_files.push(file_name);
                            }
                        }
                    }
                }

                // Save html_content to advisory_brief.html inside folder and track it as an attachment
                let brief_filename = "advisory_brief.html";
                let brief_path = format!("{}/{}", folder_name, brief_filename);
                if fs::write(&brief_path, &html_content).is_ok() {
                    downloaded_files.push(brief_filename.to_string());
                }

                let recorded_item = AdvisoryItem {
                    title,
                    date,
                    category,
                    html_content,
                    pdf_folder: folder_name,
                    downloaded_pdfs: downloaded_files,
                    sent: false,
                };

                new_advisories_found.push((unique_id, recorded_item));
            }
        }

        println!("\nChecking for next page...");
        let pagination_lis = page.find_elements("div.pagination ul li").await?;
        let mut clicked_next = false;

        for li in pagination_lis {
            if let Some(li_text) = li.inner_text().await? {
                if li_text.trim() == "Next" {
                    if let Some(class_attr) = li.attribute("class").await? {
                        if class_attr.contains("disabled") {
                            println!("The 'Next' button is disabled. We have reached the final page!");
                            break;
                        }
                    }
                    
                    if let Ok(anchor) = li.find_element("a").await {
                        println!("Clicking 'Next' page button...");
                        anchor.click().await?;
                        current_page_num += 1;
                        clicked_next = true;
                        tokio::time::sleep(Duration::from_secs(3)).await;
                    }
                    break;
                }
            }
        }

        if !clicked_next {
            println!("Reached final page sequence or no clickable pagination found.");
            break;
        }
    }

    println!("\nExecution completed successfully.");
    browser.close().await?;

    let total_new = new_advisories_found.len();
    if total_new > 0 {
        // Process all scraped new items, but only generate Gemini summary and send email for the first one.
        for (index, (unique_id, mut item)) in new_advisories_found.into_iter().enumerate() {
            if index == 0 {
                // First item: Extract PDF text, generate Gemini summary, email the user.
                let mut pdf_text = String::new();
                for pdf_name in &item.downloaded_pdfs {
                    // Skip html brief attachment when extracting pdf text
                    if pdf_name.ends_with(".html") {
                        continue;
                    }
                    let full_pdf_path = format!("{}/{}", item.pdf_folder, pdf_name);
                    if let Ok(extracted) = extract_pdf_text(&full_pdf_path) {
                        pdf_text.push_str(&extracted);
                        pdf_text.push('\n');
                    }
                }

                match generate_summary_with_gemini(
                    gemini_key,
                    &item.title,
                    &item.date,
                    &item.category,
                    &item.html_content,
                    &pdf_text,
                    &prompt_template,
                ).await {
                    Ok(summary) => {
                        if email_enabled {
                            match send_advisory_email(&item, &summary, sender_email, sender_password, &recipient_email).await {
                                Ok(_) => {
                                    item.sent = true;
                                }
                                Err(mail_err) => {
                                    eprintln!("❌ Email distribution failure: {}", mail_err);
                                }
                            }
                        }
                    }
                    Err(e) => {
                        eprintln!("Gemini summary generation failed, email skipped: {}", e);
                    }
                }
                tracking.processed_advisories.insert(unique_id, item);
            } else {
                // Other items: Save to database but skip email/Gemini as per request
                item.sent = true;
                tracking.processed_advisories.insert(unique_id, item);
            }
        }
    }

    // Now check for any unsent advisories in tracking (manually modified or failed previous runs)
    let mut sent_count = 0;
    for (_id, item) in tracking.processed_advisories.iter_mut() {
        if !item.sent {
            println!("📧 Found unsent/retry advisory: \"{}\"", item.title);
            let mut pdf_text = String::new();
            for pdf_name in &item.downloaded_pdfs {
                if pdf_name.ends_with(".html") {
                    continue;
                }
                let full_pdf_path = format!("{}/{}", item.pdf_folder, pdf_name);
                if let Ok(extracted) = extract_pdf_text(&full_pdf_path) {
                    pdf_text.push_str(&extracted);
                    pdf_text.push('\n');
                }
            }

            match generate_summary_with_gemini(
                gemini_key,
                &item.title,
                &item.date,
                &item.category,
                &item.html_content,
                &pdf_text,
                &prompt_template,
            ).await {
                Ok(summary) => {
                    if email_enabled {
                        match send_advisory_email(item, &summary, sender_email, sender_password, &recipient_email).await {
                            Ok(_) => {
                                item.sent = true;
                                sent_count += 1;
                            }
                            Err(mail_err) => {
                                eprintln!("❌ Email distribution failure: {}", mail_err);
                            }
                        }
                    }
                }
                Err(e) => {
                    eprintln!("Gemini summary generation failed, email skipped: {}", e);
                }
            }
        }
    }

    tracking.save()?;

    // Update config
    let mut s = config_state.lock().unwrap();
    let today = Local::now().format("%Y-%m-%d").to_string();
    s.last_run_date = Some(today);
    save_config(&s);

    if total_new == 0 && sent_count == 0 {
        Ok("No new advisories found today, and no unsent emails to process.".to_string())
    } else {
        Ok(format!(
            "Successfully processed. Scraped {} new advisories. Sent {} pending/unsent emails.",
            total_new, sent_count
        ))
    }
}

struct AppState {
    config: Arc<Mutex<AppConfig>>,
    status: Arc<Mutex<String>>,
    env_vars: Arc<HashMap<String, String>>,
}

impl AppState {
    fn new() -> Self {
        let config = load_config();
        let env_vars = load_env_vars();
        set_startup(config.auto_start);

        Self {
            config: Arc::new(Mutex::new(config)),
            status: Arc::new(Mutex::new("Idle".to_string())),
            env_vars: Arc::new(env_vars),
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
struct StatusUpdate {
    status: String,
    last_run_date: Option<String>,
    email_enabled: bool,
    auto_start: bool,
    prompt_template: String,
    recipient_email: String,
}

#[tauri::command]
fn get_status(state: tauri::State<'_, AppState>) -> StatusUpdate {
    let config = state.config.lock().unwrap().clone();
    let status = state.status.lock().unwrap().clone();
    StatusUpdate {
        status,
        last_run_date: config.last_run_date,
        email_enabled: config.email_enabled,
        auto_start: config.auto_start,
        prompt_template: config.prompt_template.unwrap_or_else(get_default_prompt),
        recipient_email: config.recipient_email.unwrap_or_else(|| RECIPIENT_EMAIL.to_string()),
    }
}

#[tauri::command]
fn update_config(email_enabled: bool, auto_start: bool, prompt_template: String, recipient_email: String, state: tauri::State<'_, AppState>) -> Result<(), String> {
    {
        let mut config = state.config.lock().unwrap();
        config.email_enabled = email_enabled;
        config.auto_start = auto_start;
        config.prompt_template = Some(prompt_template);
        config.recipient_email = Some(recipient_email);
        save_config(&config);
        set_startup(auto_start);
    }
    Ok(())
}

#[tauri::command]
fn trigger_scrape(state: tauri::State<'_, AppState>) -> Result<(), String> {
    let config_clone = state.config.clone();
    let status_clone = state.status.clone();
    let env_clone = state.env_vars.clone();

    tauri::async_runtime::spawn(async move {
        {
            let mut s = status_clone.lock().unwrap();
            *s = "Running...".to_string();
        }

        match run_scraping_internal(config_clone, status_clone.clone(), env_clone).await {
            Ok(msg) => {
                let mut s = status_clone.lock().unwrap();
                *s = format!("Success: {}", msg);
            }
            Err(e) => {
                let mut s = status_clone.lock().unwrap();
                *s = format!("Error: {}", e);
            }
        }
    });

    Ok(())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .manage(AppState::new())
        .invoke_handler(tauri::generate_handler![get_status, update_config, trigger_scrape])
        .setup(|app| {
            let state = app.state::<AppState>();
            let today = Local::now().format("%Y-%m-%d").to_string();
            let last_run = {
                let config = state.config.lock().unwrap();
                config.last_run_date.clone()
            };

            if last_run.as_ref() == Some(&today) {
                let mut s = state.status.lock().unwrap();
                *s = "Skipped: Already checked today.".to_string();
            } else {
                let config_clone = state.config.clone();
                let status_clone = state.status.clone();
                let env_clone = state.env_vars.clone();

                tauri::async_runtime::spawn(async move {
                    {
                        let mut s = status_clone.lock().unwrap();
                        *s = "Running auto-scrape...".to_string();
                    }
                    match run_scraping_internal(config_clone, status_clone.clone(), env_clone).await {
                        Ok(msg) => {
                            let mut s = status_clone.lock().unwrap();
                            *s = format!("Success: {}", msg);
                        }
                        Err(e) => {
                            let mut s = status_clone.lock().unwrap();
                            *s = format!("Error: {}", e);
                        }
                    }
                });
            }

            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
