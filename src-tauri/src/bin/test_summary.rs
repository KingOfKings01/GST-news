use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use serde::{Deserialize, Serialize};
use lettre::transport::smtp::authentication::Credentials;
use lettre::{Message, AsyncSmtpTransport, Tokio1Executor, AsyncTransport};
use lettre::message::{header::ContentType, Attachment, MultiPart, SinglePart};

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
    fn save(&self) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        let path = get_base_path().join("storage/metadata.json");
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let serialized = serde_json::to_string_pretty(self)?;
        fs::write(path, serialized)?;
        Ok(())
    }
}

fn get_base_path() -> PathBuf {
    if let Ok(exe_path) = std::env::current_exe() {
        let mut base = exe_path.clone();
        for _ in 0..5 {
            base.pop();
            if base.join(".env").exists() {
                return base;
            }
        }
    }
    Path::new("E:/Data/code master/GST_News").to_path_buf()
}

fn load_env_vars() -> HashMap<String, String> {
    let mut vars = HashMap::new();
    let env_path = get_base_path().join(".env");
    if env_path.exists() {
        if let Ok(content) = fs::read_to_string(&env_path) {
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
        }
    }
    for (k, v) in std::env::vars() {
        vars.insert(k, v);
    }
    vars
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

async fn generate_summary_with_gemini(
    api_key: &str,
    title: &str,
    date: &str,
    category: &str,
    html_content: &str,
    pdf_text: &str,
) -> Result<String, Box<dyn std::error::Error + Send + Sync>> {
    let client = reqwest::Client::new();
    let url = format!(
        "https://generativelanguage.googleapis.com/v1beta/models/gemini-2.5-flash:generateContent?key={}",
        api_key
    );

    let template_path = get_base_path().join("email_format.md");
    let template = fs::read_to_string(template_path).unwrap_or_default();

    let prompt = get_default_prompt()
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
        // Resolve absolute path (support running from tauri target directory as well)
        let full_pdf_path = if Path::new(pdf_name).is_absolute() {
            pdf_name.clone()
        } else if Path::new(&item.pdf_folder).is_absolute() {
            format!("{}/{}", item.pdf_folder, pdf_name)
        } else {
            get_base_path().join(&item.pdf_folder).join(pdf_name).to_string_lossy().to_string()
        };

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
        } else {
            println!("   ⚠️ Attachment not found: {}", full_pdf_path);
        }
    }

    let email = Message::builder()
        .from(sender_email.parse()?)
        .to(RECIPIENT_EMAIL.parse()?)
        .subject(format!("GST Alert: {}", item.title))
        .multipart(mbox)?;

    let creds = Credentials::new(sender_email.to_string(), sender_password.to_string());
    let mailer: AsyncSmtpTransport<Tokio1Executor> = AsyncSmtpTransport::<Tokio1Executor>::starttls_relay(SMTP_SERVER)?
        .port(SMTP_PORT)
        .credentials(creds)
        .build();

    mailer.send(email).await?;
    println!("🚀 Email delivered successfully to {}!", RECIPIENT_EMAIL);
    Ok(())
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let env_vars = load_env_vars();
    let gemini_key = env_vars.get("GEMINI").expect("GEMINI key not found in .env");
    let sender_email = env_vars.get("EMAIL").expect("EMAIL key not found in .env");
    let sender_password = env_vars.get("PASSWORD").expect("PASSWORD key not found in .env");
    
    let metadata_path = get_base_path().join("storage/metadata.json");
    if !metadata_path.exists() {
        println!("No metadata.json found at {:?}", metadata_path);
        return Ok(());
    }

    let content = fs::read_to_string(metadata_path)?;
    let mut state: TrackingState = serde_json::from_str(&content)?;
    
    // Find an advisory that hasn't been sent yet
    let mut target_id = None;
    for (id, item) in &state.processed_advisories {
        if !item.sent {
            target_id = Some(id.clone());
            break;
        }
    }

    let (id, mut item) = match target_id {
        Some(id) => {
            let item = state.processed_advisories.get(&id).unwrap().clone();
            println!("Found unsent advisory: \"{}\"", item.title);
            (id, item)
        }
        None => {
            println!("No unsent advisories (with \"sent\": false) found in metadata.json.");
            println!("To resend an email for any advisory, please set its \"sent\" field to false in storage/metadata.json.");
            println!("Falling back to the latest processed advisory by default.");
            let latest_entry = state.processed_advisories.iter().last();
            match latest_entry {
                Some((id, item)) => (id.clone(), item.clone()),
                None => {
                    println!("No processed advisories found in metadata.json at all.");
                    return Ok(());
                }
            }
        }
    };

    println!("\nTarget Advisory: \"{}\"", item.title);
    println!("Date: {}", item.date);

    // Extract PDF content
    let mut pdf_text = String::new();
    for pdf_name in &item.downloaded_pdfs {
        if pdf_name.ends_with(".html") {
            continue;
        }
        let full_pdf_path = if Path::new(pdf_name).is_absolute() {
            pdf_name.clone()
        } else if Path::new(&item.pdf_folder).is_absolute() {
            format!("{}/{}", item.pdf_folder, pdf_name)
        } else {
            get_base_path().join(&item.pdf_folder).join(pdf_name).to_string_lossy().to_string()
        };

        if Path::new(&full_pdf_path).exists() {
            println!("Extracting text from PDF: {:?}", full_pdf_path);
            if let Ok(extracted) = pdf_extract::extract_text(&full_pdf_path) {
                pdf_text.push_str(&extracted);
                pdf_text.push('\n');
            }
        }
    }

    println!("Successfully extracted {} characters of PDF text.", pdf_text.len());

    println!("\n--- Requesting Summary from Gemini API ---");
    let summary = generate_summary_with_gemini(
        gemini_key,
        &item.title,
        &item.date,
        &item.category,
        &item.html_content,
        &pdf_text,
    ).await?;

    println!("\n================ GEMINI SUMMARY OUTPUT ================\n");
    println!("{}", summary);
    println!("\n=======================================================\n");

    println!("Sending email...");
    send_advisory_email(&item, &summary, sender_email, sender_password).await?;

    // Mark as sent and save back to metadata.json
    item.sent = true;
    state.processed_advisories.insert(id, item);
    state.save()?;
    println!("Updated sent status to true in metadata.json");

    Ok(())
}
