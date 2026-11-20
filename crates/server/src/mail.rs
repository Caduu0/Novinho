//! Envio de e-mail por SMTP (opcional). Config por variáveis de ambiente:
//! SMTP_HOST, SMTP_PORT (587), SMTP_USER, SMTP_PASS, SMTP_FROM, SMTP_TLS (starttls|tls|none).

use lettre::{
    message::Mailbox,
    transport::smtp::authentication::Credentials,
    AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor,
};

pub struct Mailer {
    transport: AsyncSmtpTransport<Tokio1Executor>,
    from: Mailbox,
}

impl Mailer {
    /// `None` se SMTP_HOST/SMTP_FROM não estiverem definidos ou forem inválidos.
    pub fn from_env() -> Option<Mailer> {
        let host = std::env::var("SMTP_HOST").ok().filter(|s| !s.is_empty())?;
        let from: Mailbox = match std::env::var("SMTP_FROM").ok()?.parse() {
            Ok(m) => m,
            Err(e) => {
                eprintln!("SMTP_FROM inválido: {e}; e-mail desligado");
                return None;
            }
        };
        let port: u16 = std::env::var("SMTP_PORT").ok().and_then(|p| p.parse().ok()).unwrap_or(587);
        let tls = std::env::var("SMTP_TLS").unwrap_or_else(|_| "starttls".into());
        let builder = match tls.as_str() {
            "tls" => AsyncSmtpTransport::<Tokio1Executor>::relay(&host),
            "none" => Ok(AsyncSmtpTransport::<Tokio1Executor>::builder_dangerous(&host)),
            _ => AsyncSmtpTransport::<Tokio1Executor>::starttls_relay(&host),
        };
        let mut builder = match builder {
            Ok(b) => b.port(port),
            Err(e) => {
                eprintln!("SMTP inválido: {e}; e-mail desligado");
                return None;
            }
        };
        if let (Ok(u), Ok(p)) = (std::env::var("SMTP_USER"), std::env::var("SMTP_PASS")) {
            if !u.is_empty() {
                builder = builder.credentials(Credentials::new(u, p));
            }
        }
        Some(Mailer { transport: builder.build(), from })
    }

    pub async fn send(&self, to: &str, subject: &str, body: String) -> Result<(), String> {
        let to: Mailbox = to.parse().map_err(|e| format!("destinatário inválido: {e}"))?;
        let msg = Message::builder()
            .from(self.from.clone())
            .to(to)
            .subject(subject)
            .body(body)
            .map_err(|e| e.to_string())?;
        self.transport.send(msg).await.map(|_| ()).map_err(|e| e.to_string())
    }

    /// E-mail com versão HTML e texto simples (para clientes que não mostram HTML).
    pub async fn send_html(&self, to: &str, subject: &str, text: String, html: String) -> Result<(), String> {
        let to: Mailbox = to.parse().map_err(|e| format!("destinatário inválido: {e}"))?;
        let msg = Message::builder()
            .from(self.from.clone())
            .to(to)
            .subject(subject)
            .multipart(lettre::message::MultiPart::alternative_plain_html(text, html))
            .map_err(|e| e.to_string())?;
        self.transport.send(msg).await.map(|_| ()).map_err(|e| e.to_string())
    }
}
