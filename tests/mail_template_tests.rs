use chrono::{Datelike, TimeZone};
use serde_json::json;
use tianting::domains::mail::{MailTemplate, DEFAULT_BODY_TEMPLATE, DEFAULT_SUBJECT};

#[test]
fn no_template_fields_falls_back_to_defaults() {
    let data = json!({});
    assert!(MailTemplate::from_config(&data).unwrap().is_none());
    let default = MailTemplate::default();
    assert_eq!(default.subject, DEFAULT_SUBJECT);
    assert!(default.body_template.contains("{code}"));
    let (subject, body) = default.render("012345", "tester");
    assert_eq!(subject, DEFAULT_SUBJECT);
    assert!(body.contains("012345"));
    assert!(body.contains("你的天庭验证码：012345"));
    assert!(body.contains("15 分钟内有效"));
    assert!(body.contains("For tester | TianTing"));
    assert!(
        !body.contains("{code}") && !body.contains("{name}"),
        "占位符必须被替换掉"
    );
}

#[test]
fn config_can_override_subject_and_body() {
    let data = json!({
        "subject": "【天庭】你的通行令",
        "body_template": "口令：{code}\n十分钟后作废。"
    });
    let template = MailTemplate::from_config(&data)
        .expect("valid template")
        .expect("template present");
    assert_eq!(template.subject, "【天庭】你的通行令");
    let (subject, body) = template.render("654321", "tester");
    assert_eq!(subject, "【天庭】你的通行令");
    assert!(body.contains("654321"));
    assert!(body.contains("十分钟后作废"));
}

#[test]
fn body_without_code_placeholder_is_rejected() {
    let data = json!({ "body_template": "这条邮件里居然没有验证码" });
    let error = MailTemplate::from_config(&data).expect_err("missing placeholder rejected");
    assert!(error.contains("{code}"));
}

#[test]
fn subject_override_alone_keeps_default_body() {
    let data = json!({ "subject": "只有主题变了" });
    let template = MailTemplate::from_config(&data)
        .expect("valid")
        .expect("present");
    assert_eq!(template.subject, "只有主题变了");
    assert_eq!(template.body_template, DEFAULT_BODY_TEMPLATE);
}

#[test]
fn default_template_ships_both_html_cards_with_code() {
    let template = MailTemplate::default();
    for variant in [template.html_dark.as_ref(), template.html_light.as_ref()] {
        let html = variant.expect("default ships both cards");
        assert!(html.contains("{code}"));
        assert!(html.contains("云端来件，请予查收："));
        // 名字只进 From 显示名，不进正文
        assert!(!html.contains("浮生殿街道办事处"));
        assert!(html.contains("15 分钟内有效"));
        assert!(html.contains("如果你没有请求这个验证码，请忽略这封邮件。"));
        assert!(!html.contains("10 分钟内有效"));
    }
}

#[test]
fn render_html_selects_by_daytime() {
    let template = MailTemplate::default();
    let dark = template
        .render_html("111111", "tester", false)
        .expect("dark card");
    let light = template
        .render_html("111111", "tester", true)
        .expect("light card");
    assert!(dark.contains("#16161f") && !dark.contains("#f8f4ed"));
    assert!(light.contains("#f8f4ed") && !light.contains("#16161f"));
    assert!(dark.contains("111111") && light.contains("111111"));
    assert!(dark.contains("你的验证码是：111111，此验证码将在15分钟后失效。"));
    // 占位符不能残留
    assert!(!dark.contains("{code}") && !light.contains("{code}"));
}

#[test]
fn html_only_cards_fall_back_to_each_other() {
    let mut template = MailTemplate::default();
    template.html_light = None;
    assert_eq!(
        template
            .render_html("222222", "tester", true)
            .expect("falls back to dark"),
        template
            .render_html("222222", "tester", false)
            .expect("dark")
    );
    template.html_dark = None;
    assert!(
        template.render_html("222222", "tester", false).is_none(),
        "两层都空则只发纯文本"
    );
}

#[test]
fn config_html_must_carry_code_placeholder() {
    let data = json!({ "html_template": "<b>没有验证码的邮件</b>" });
    let error = MailTemplate::from_config(&data).expect_err("placeholder required");
    assert!(error.contains("html_template"));
}

#[test]
fn daytime_rule_matches_login_page_window() {
    use chrono::Utc;
    let at =
        |hour: u32, min: u32, sec: u32| Utc.with_ymd_and_hms(2026, 10, 1, hour, min, sec).unwrap();
    // 北京时间 = UTC+8；07:30–18:00 为白天
    assert!(
        !tianting::domains::mail::is_daytime_for(at(23, 29, 59)),
        "北京 07:29:59"
    );
    assert!(
        tianting::domains::mail::is_daytime_for(at(23, 30, 0)),
        "北京 07:30:00 起为白天"
    );
    assert!(
        tianting::domains::mail::is_daytime_for(at(9, 59, 59)),
        "北京 17:59:59 仍为白天"
    );
    assert!(
        !tianting::domains::mail::is_daytime_for(at(10, 0, 0)),
        "北京 18:00:00 起为夜晚"
    );
}

#[test]
fn display_name_resolution_prefers_username_then_email_then_default() {
    use tianting::domains::mail::resolve_display_name;
    assert_eq!(
        resolve_display_name(Some("苏迁安"), "12345678@qq.com"),
        "苏迁安"
    );
    assert_eq!(
        resolve_display_name(Some("  空格名  "), "12345678@qq.com"),
        "空格名"
    );
    assert_eq!(
        resolve_display_name(Some("   "), "coolname@qq.com"),
        "coolname"
    );
    assert_eq!(resolve_display_name(None, "coolname@qq.com"), "coolname");
    assert_eq!(resolve_display_name(None, "12345678@qq.com"), "陌路人");
    assert_eq!(resolve_display_name(None, "abcdef@qq.com"), "abcdef");
    // 混合字母数字也算名字，纯数字不算
    assert_eq!(resolve_display_name(None, "abc123@qq.com"), "abc123");
}

#[test]
fn long_or_control_names_are_sanitized() {
    use tianting::domains::mail::resolve_display_name;
    let long = "a".repeat(50);
    assert_eq!(
        resolve_display_name(Some(&long), "x@qq.com")
            .chars()
            .count(),
        32
    );
    assert_eq!(
        resolve_display_name(
            Some(
                "两
行"
            ),
            "x@qq.com"
        ),
        "两行"
    );
}

#[test]
fn html_render_escapes_user_display_name() {
    let template = MailTemplate::default();
    let html = template
        .render_html("111111", "<script>alert(1)</script>", false)
        .expect("dark card");
    assert!(!html.contains("<script>"));
    assert!(html.contains("&lt;script&gt;"));
    assert!(html.contains("For &lt;script&gt;alert(1)&lt;/script&gt; | TianTing ©"));
    // 纯文本层不做转义
    let (_, plain) = template.render("111111", "<b>粗体</b>");
    assert!(plain.contains("<b>粗体</b>"));
}

#[test]
fn footer_carries_current_year() {
    let template = MailTemplate::default();
    let html = template
        .render_html("111111", "tester", false)
        .expect("card");
    let year = chrono::Utc::now().year().to_string();
    assert!(html.contains(&format!("For tester | TianTing © {year}")));
}

#[test]
fn preheader_replaces_hidden_placeholder_without_display_none() {
    use tianting::domains::mail::DEFAULT_PREHEADER;
    let template = MailTemplate::default();
    for daytime in [true, false] {
        let html = template
            .render_html("111111", "tester", daytime)
            .expect("card");
        let expected = DEFAULT_PREHEADER.replace("{code}", "111111");
        assert!(html.contains(&expected), "预览文字必须渲染进 HTML");
        // QQ 邮箱的预览抓取器会整段剔除 display:none 节点，导致回退去抓正文
        assert!(!html.contains("display:none"));
        assert!(
            html.contains("&#847;&zwnj;&nbsp;"),
            "必须有隐形垫字符把正文挤出预览窗口"
        );
        assert!(!html.contains("__PREHEADER__"), "占位符不能残留");
    }
}

#[test]
fn config_can_override_preheader_with_placeholders() {
    let data = json!({ "preheader": "来自天庭的{code}通行凭证，致{name}" });
    let template = MailTemplate::from_config(&data)
        .expect("valid")
        .expect("present");
    assert_eq!(
        template.subject, DEFAULT_SUBJECT,
        "只配 preheader 不影响其他字段"
    );
    let html = template
        .render_html("654321", "tester", false)
        .expect("card");
    assert!(html.contains("来自天庭的654321通行凭证，致tester"));
    assert!(
        !html.contains("{code}"),
        "preheader 与正文里的 {{code}} 占位符都必须被替换掉"
    );
}
