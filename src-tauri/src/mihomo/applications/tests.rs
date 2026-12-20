//! 用合成路径验证归属优先级，不需要安装被测应用。
use super::*;

/// 无版本资源和父进程信息时，仍可利用进程名和可辨认的安装目录。
fn owner(path: &str) -> Owner {
    classify(file("", path), path, &Version::default(), None)
}

/// 不依赖路径和版本资源，命令行进程和内置工具也归入 ChatGPT。
#[test]
fn chatgpt_tools_share_one_application() {
    let chat = owner(r"C:\Apps\ChatGPT\ChatGPT.exe");
    for path in [
        r"C:\Apps\ChatGPT\resources\codex.exe",
        r"C:\Program Files\WindowsApps\OpenAI.Codex_26.1_x64__example\app\resources\codex-x86_64-pc-windows-msvc.exe",
    ] {
        assert_eq!(owner(path), chat);
    }
    assert_eq!(
        classify(
            "codex.exe",
            "",
            &Version {
                name: "ChatGPT".into(),
                company: String::new()
            },
            None
        ),
        chat
    );
    for file in [
        "codex.exe",
        "Codex-CLI.EXE",
        "codex-computer-use.exe",
        "node_repl.exe",
        "codex-aarch64-pc-windows-msvc.exe",
    ] {
        assert_eq!(owner(file), chat);
    }
    assert_ne!(owner("codex-other.exe"), chat);
    assert_eq!(
        classify(
            "codex.exe",
            r"D:\Tools\codex.exe",
            &Version::default(),
            Some((r"D:\ChatGPT.exe", &Version::default()))
        ),
        chat
    );
}

/// 只归并产品专用助手，不因发行商或相同前缀混入其他应用。
#[test]
fn product_specific_helpers_share_their_main_executable() {
    for (main, helpers) in [
        ("HrASMain", &["PCASPac", "PCASHive"][..]),
        (
            "PgyVisitorEnt",
            &[
                "PgyVisitorEntSafe",
                "PgyVisitorEntSvr",
                "PgyVisitorEntProcess",
            ],
        ),
        (
            "MuMuNxMain",
            &["MuMuNxService", "MuMuNxUpdater", "MumuRemoteHealthd"],
        ),
        ("mCloud", &["mountSpace"]),
        ("git", &["git-remote-https"]),
    ] {
        let expected = owner(&format!("{main}.exe"));
        assert!(expected.key.starts_with("brand:"));
        for helper in helpers {
            assert_eq!(owner(&format!("{helper}.exe")), expected);
        }
    }
    assert_ne!(owner("HrASMain.exe"), owner("HipsDaemon.exe"));
    assert_ne!(owner("MuMuNxMain.exe"), owner("MuMuNxOther.exe"));
    assert_ne!(owner("PgyVisitorEnt.exe"), owner("OrayShare.exe"));
}

#[test]
fn helpers_follow_their_apps_but_games_do_not() {
    let wechat = owner("Weixin.exe");
    assert_eq!(owner("WeChatAppExRenderer.exe"), wechat);
    assert_eq!(owner(r"C:\Tencent\WeChat\plugins\OtherHelper.exe"), wechat);
    assert_ne!(owner("WeChatWork.exe"), wechat);
    let steam = owner("Steam.exe");
    assert_eq!(owner("steamwebhelper.exe"), steam);
    assert_ne!(owner(r"C:\Steam\steamapps\common\Game\bin\node.exe"), steam);
}

/// 企业微信主程序和 Web 进程同组，个人微信及名称相似的第三方应用不应被合并。
#[test]
fn wecom_has_a_separate_identity() {
    let work = owner("WXWork.exe");
    assert_eq!(work.key, "brand:wecom");
    assert_eq!(work.name, "企业微信");
    assert_eq!(owner("wxworkWEB.EXE"), work);
    assert_eq!(owner(r"C:\Apps\WXWork\bin\node.exe"), work);
    assert_ne!(owner("WeChat.exe"), work);
    assert_ne!(owner("WXWorkWebTools.exe"), work);
}

#[test]
fn same_runtime_has_distinct_hosts() {
    let none = Version::default();
    let node = r"C:\Program Files\nodejs\node.exe";
    let host = |path| classify("node.exe", node, &none, Some((path, &none)));
    assert_eq!(host(r"D:\Editors\Code.exe"), owner("code.exe"));
    assert_eq!(host(r"D:\Editors\Cursor.exe"), owner("cursor.exe"));
    assert_ne!(host(r"D:\Editors\Code.exe"), host(r"D:\Editors\Cursor.exe"));
    assert_eq!(host(r"C:\Windows\System32\cmd.exe"), owner(node));
    assert_ne!(
        owner(r"C:\Apps\AppA\resources\node.exe"),
        owner(r"C:\Apps\AppB\bin\node.exe")
    );
    assert_eq!(
        owner(r"C:\Apps\AppA\resources\node.exe"),
        owner(r"C:\Apps\AppA\AppA.exe")
    );
    assert_eq!(
        owner(r"C:\Apps\AppB\jbr\bin\java.exe"),
        owner(r"C:\Apps\AppB\AppB.exe")
    );
    assert_eq!(
        owner(r"C:\Apps\AppB\app-2.0\electron.exe"),
        owner(r"C:\Apps\AppB\AppB.exe")
    );
    assert_ne!(
        owner(r"C:\Apps\AppA\AppA.exe"),
        owner(r"D:\Apps\AppA\AppA.exe")
    );
    assert_eq!(owner(r"C:\Users\PrivateUser\bin\node.exe").name, "Node.js");
    assert_eq!(
        owner(r"C:\Apps\ProductA\node.exe"),
        owner(r"C:\Apps\ProductA\ProductA.exe")
    );
    assert_ne!(
        owner(r"C:\Users\ChatGPT\Downloads\node.exe"),
        owner("ChatGPT.exe")
    );
}

#[test]
fn company_and_product_must_both_match() {
    let app = |exe: &str, company: &str, product: &str| {
        classify(
            exe,
            "",
            &Version {
                name: product.into(),
                company: company.into(),
            },
            None,
        )
    };
    let first = app("a.exe", "Acme", "Studio");
    assert_eq!(first, app("b.exe", "Acme", "Studio"));
    assert_ne!(first, app("c.exe", "Acme", "Browser"));
    assert_ne!(first, app("d.exe", "Contoso", "Studio"));
    assert_eq!(owner(""), Owner::default());
}

/// 同一插件可安装在不同 IDE 下，不能被版本资源中的 Node.js 误合并。
#[test]
fn ide_plugins_and_embedded_browsers_follow_their_installation() {
    let v = Version {
        name: "Node.js".into(),
        company: "Node.js".into(),
    };
    for (folder, app) in [
        ("IntelliJIdea2025.3", "idea64.exe"),
        ("WebStorm2025.3", "webstorm64.exe"),
    ] {
        let path = format!(
            r"C:\Users\user\AppData\Roaming\JetBrains\{folder}\plugins\coding-copilot-jetbrains\bin\fusion-win-x64.exe"
        );
        assert_eq!(classify("fusion-win-x64.exe", &path, &v, None), owner(app));
    }
    assert_eq!(
        owner(r"D:\JetBrains\IntelliJ IDEA 2\jbr\bin\jcef_helper.exe"),
        owner("idea64.exe")
    );
    assert_eq!(
        owner(r"D:\JetBrains\WebStorm\jbr\bin\cef_server.exe"),
        owner("webstorm64.exe")
    );
    assert_ne!(
        owner(r"D:\JetBrains\WebStormTools\jbr\bin\cef_server.exe"),
        owner("webstorm64.exe")
    );
    assert_ne!(
        owner(r"D:\JetBrains\WebStorm\projects\foo\bin\node.exe"),
        owner("webstorm64.exe")
    );
    assert_ne!(classify("fusion-win-x64.exe", "", &v, None).name, "Node.js");
    assert_ne!(
        owner(r"C:\Program Files\Microsoft\EdgeWebView\Application\123.0.0\msedgewebview2.exe")
            .name,
        "Application"
    );
}

/// 用真实排行中的主进程和后台组件名验证归并，保持同厂商的独立产品分开。
#[test]
fn known_companions_are_scoped_to_their_products() {
    for (app, children) in [
        (
            "WXWork",
            &["WXWorkWeb", "WXDrive_x64", "WeMailNode_x64", "wecom-agent"][..],
        ),
        ("aTrust", &["aTrustAgent", "aTrustXtunnel", "aTrustTray"]),
        ("GameViewer", &["GameViewerServer"]),
        ("MSPCManager", &["MSPCManagerCore", "MSPCManagerService"]),
        ("SodaMusic", &["SodaMusicLauncher"]),
        ("抖音聊天", &["抖音聊天_guard"]),
    ] {
        for child in children {
            assert_eq!(owner(&format!("{child}.EXE")), owner(&format!("{app}.exe")));
        }
    }
    assert_eq!(
        owner(r"C:\Apps\WXWork\5.0.1\wemail\WeMail.exe"),
        owner("WXWork.exe")
    );
    assert_eq!(owner("WeMail.exe"), owner("WXWork.exe"));
    assert_ne!(owner("ECAgent.exe"), owner("aTrust.exe"));
    assert_eq!(
        owner(r"C:\WindowsApps\OpenAI.Codex_26_x64\app\resources\cua_node\bin\node_repl.exe"),
        owner("ChatGPT.exe")
    );
    assert_ne!(owner("node.exe"), owner("ChatGPT.exe"));
    assert_eq!(
        owner(r"C:\WindowsApps\OpenAI.CodexPrimaryRuntime.v26_x64\dependencies\node\bin\node.exe"),
        owner("ChatGPT.exe")
    );
}

/// 优先主程序。辅助进程只能借用已核实、归属一致的宿主图标。
#[cfg(windows)]
#[test]
fn icon_candidates_match_the_final_owner() {
    let empty = Version::default();
    let main = r"C:\Apps\WXWork\WXWork.exe";
    let web = r"C:\Apps\WXWork\WXWorkWeb.exe";
    let work = owner(main);
    assert_eq!(
        icon_paths(&work, main, &empty, None),
        (Some(main.into()), None)
    );
    assert_eq!(icon_paths(&work, web, &empty, None), (None, None));
    assert_eq!(
        icon_paths(&work, web, &empty, Some((main, &empty))),
        (None, Some(main.into()))
    );
    let host = r"C:\Apps\Cursor\Cursor.exe";
    let node = r"C:\Program Files\nodejs\node.exe";
    let editor = owner(host);
    assert_eq!(
        icon_paths(&editor, node, &empty, Some((host, &empty))),
        (None, Some(host.into()))
    );
    assert_eq!(
        icon_paths(&editor, node, &empty, Some((r"C:\Windows\cmd.exe", &empty))),
        (None, None)
    );
    let child = r"C:\Apps\ChatGPT\resources\codex.exe";
    assert_eq!(icon_paths(&owner(child), child, &empty, None), (None, None));
}
