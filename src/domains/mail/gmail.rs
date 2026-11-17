//! Gmail 适配器：SMTP 587（STARTTLS）+ 应用专用密码，每次发送新建连接。
//! 端口选择依据：tls-probe 实测本机代理环境下 465 隐式 TLS 握手会被干扰，
//! 587 STARTTLS 稳定；587 也是 RFC 8314 规定的标准邮件提交端口。

use crate::domains::mail::{MailDeliveryError, MailTemplate, Mailer, SMTP_HOST, SMTP_PORT};
use lettre::message::{Mailbox, MultiPart, SinglePart};
use lettre::{AsyncSmtpTransport, AsyncTransport};

pub struct GmailMailer {
    pub sender_name: String,
    pub address: String,
    pub password: String,
    pub template: MailTemplate,
}

impl GmailMailer {
    pub fn new(sender_name: &str, address: &str, password: &str, template: MailTemplate) -> Self {
        Self {
            sender_name: sender_name.trim().to_string(),
            address: address.trim().to_string(),
            password: password.to_string(),
            template,
        }
    }

    fn build_message(
        &self,
        email: &str,
        code: &str,
        display_name: &str,
    ) -> Result<lettre::Message, MailDeliveryError> {
        let failure = || MailDeliveryError::default();
        let from = Mailbox::new(
            Some(self.sender_name.clone()),
            self.address.parse().map_err(|_| failure())?,
        );
        let to: Mailbox = email.parse().map_err(|_| failure())?;
        let (subject, plain) = self.template.render(code, display_name);
        let html =
            self.template
                .render_html(code, display_name, crate::domains::mail::is_daytime_now());
        let builder = lettre::Message::builder()
            .from(from)
            .to(to)
            .subject(subject);
        match html {
            Some(html) => builder.multipart(MultiPart::alternative_plain_html(plain, html)),
            None => builder.singlepart(
                SinglePart::builder()
                    .header(lettre::message::header::ContentType::TEXT_PLAIN)
                    .body(plain),
            ),
        }
        .map_err(|_| failure())
    }

    fn build_transport(
        &self,
    ) -> Result<AsyncSmtpTransport<lettre::Tokio1Executor>, MailDeliveryError> {
        Ok(
            AsyncSmtpTransport::<lettre::Tokio1Executor>::starttls_relay(SMTP_HOST)
                .map_err(|_| MailDeliveryError::default())?
                .port(SMTP_PORT)
                .credentials(lettre::transport::smtp::authentication::Credentials::new(
                    self.address.clone(),
                    self.password.clone(),
                ))
                .build(),
        )
    }

    fn send_code_once(
        &self,
        email: &str,
        code: &str,
        display_name: &str,
    ) -> Result<(), MailDeliveryError> {
        let failure = || MailDeliveryError::default();
        let message = self.build_message(email, code, display_name)?;
        let transport = self.build_transport()?;
        match tokio::runtime::Handle::try_current() {
            Ok(handle) => match handle.block_on(transport.send(message)) {
                Ok(_) => Ok(()),
                Err(error) => {
                    tracing::warn!(error = %error, "Gmail delivery failed");
                    Err(failure())
                }
            },
            Err(_) => Err(failure()),
        }
    }
}

impl Mailer for GmailMailer {
    fn ready(&self) -> bool {
        true
    }

    fn send_code(
        &self,
        email: &str,
        code: &str,
        display_name: &str,
    ) -> Result<(), MailDeliveryError> {
        // 代理节点轮换会让 TLS 握手偶发失败；对连接阶段做最多 3 次尝试。
        // 发件内容固定，重试最多让同一封验证码邮件送达两次，无副作用。
        let mut last_error = MailDeliveryError::default();
        for attempt in 1..=3 {
            match self.send_code_once(email, code, display_name) {
                Ok(()) => return Ok(()),
                Err(error) => {
                    tracing::warn!(attempt, error = %error, "Gmail delivery attempt failed");
                    last_error = error;
                    std::thread::sleep(std::time::Duration::from_millis(400 * attempt as u64));
                }
            }
        }
        Err(last_error)
    }
}
