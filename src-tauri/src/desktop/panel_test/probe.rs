//! 独立 Windows 桌面联调。把测试程序和随包 mihomo.exe 放进同一临时目录后单独运行。
use super::{wait, wait_window};
use crate::{config, desktop, mihomo};
use std::{
    io::{BufRead, BufReader, Write},
    net::TcpListener,
    os::windows::process::CommandExt,
    process::{Command, Stdio},
    time::Duration,
};

/// 真实进程、独立监听器、双窗口和规则保存一起验证。只允许在空的隔离配置目录执行。
#[test]
#[ignore = "需要 Windows 交互桌面、本地前端、带 Tk 的 Python 和测试用内核，会短暂移动鼠标"]
fn probe_loopback() {
    let dir = std::path::PathBuf::from(std::env::var_os("CLASH_BEE_TEST_DIR").unwrap());
    assert!(dir.is_absolute() && dir.read_dir().unwrap().next().is_none());
    assert!(crate::platform::allow_network_change().is_err());
    mihomo::binary().expect("测试程序旁需要已校验的 mihomo.exe");
    let mut child = Command::new("python")
        .args([
            "-I",
            "-u",
            concat!(env!("CARGO_MANIFEST_DIR"), "/../tests/probe_target.py"),
        ])
        .creation_flags(0x0800_0000)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut output = BufReader::new(child.stdout.take().unwrap()).lines();
    let ports = output
        .next()
        .unwrap()
        .unwrap()
        .split_whitespace()
        .map(|n| n.parse::<u16>().unwrap())
        .collect::<Vec<_>>();
    let [target, node] = ports[..] else {
        panic!("缺少测试端口")
    };
    let port = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    config::usage_notice(true).unwrap();
    let content = format!(
        "mixed-port: {port}
allow-lan: false
mode: rule
find-process-mode: always
tun: {{enable: false}}
proxies:
  - {{name: ProbeNode, type: http, server: 127.0.0.1, port: {node}}}
proxy-groups:
  - {{name: ProbeGroup, type: select, proxies: [ProbeNode]}}
rules: ['DST-PORT,{target},ProbeGroup', 'MATCH,DIRECT']"
    );
    config::execute(config::Request::ImportFile {
        name: "Probe loopback".into(),
        content,
    })
    .unwrap();
    let mut context: tauri::Context<tauri::Wry> = tauri::generate_context!();
    context.config_mut().identifier = "com.clashbee.probe-test".into();
    context.config_mut().app.app_directories_override = Some(
        tauri::utils::config::AppDirectoriesOverride::Root(dir.join("webview")),
    );
    let app = tauri::Builder::default()
        .any_thread()
        .setup(desktop::setup)
        .invoke_handler(tauri::generate_handler![
            crate::client,
            desktop::desktop_notice,
            desktop::desktop_preferences,
            desktop::desktop_status,
            desktop::probe::open_probe,
            desktop::probe::probe_action
        ])
        .build(context)
        .unwrap();
    let handle = app.handle().clone();
    let test = std::thread::spawn(move || {
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let mut action = |cmd: String| {
                writeln!(child.stdin.as_mut().unwrap(), "{cmd}").unwrap();
                assert_eq!(output.next().unwrap().unwrap(), "ok");
            };
            let main = wait_window(&handle, "main");
            wait(&main, "document.querySelector('.probe-entry')");
            config::core(mihomo::Operation::Connect {
                enabled: true,
                adopt: false,
            })
            .unwrap();
            wait(&main, "document.querySelector('.power[aria-pressed=true]')");
            action(format!("split {port}"));
            println!("回环接收端已分别验证直连 16 KiB、经代理节点 48 KiB");
            main.eval("document.querySelector('.probe-entry').click()")
                .unwrap();
            let probe = wait_window(&handle, "probe");
            wait(&probe, "document.querySelector('.pick small')");
            let position = probe.inner_position().unwrap();
            let scale = probe.scale_factor().unwrap();
            let x = position.x + (68. * scale) as i32;
            let y = position.y + (101. * scale) as i32;
            let hwnd = probe.hwnd().unwrap().0 as usize;
            std::thread::sleep(Duration::from_millis(300));
            action(format!("drag {x} {y} {hwnd}"));
            wait(
                &probe,
                "document.querySelector('.identity small')?.textContent.toLowerCase().includes('python')",
            );
            wait(
                &probe,
                "document.querySelectorAll('.line').length === 2 && document.querySelector('.probe-meter')?.innerText.includes('75%') && document.querySelector('.probe-meter')?.innerText.includes('25%')",
            );
            probe
                .eval("document.querySelector('.line button').click()")
                .unwrap();
            wait(
                &probe,
                &format!(
                    "document.querySelector('dl')?.innerText.includes('ProbeGroup → ProbeNode') && document.querySelector('dl')?.innerText.includes('{target}')"
                ),
            );
            println!("拖拽识别 Python 窗口通过，流量占比和命中端口、策略组、节点一致");
            let before = mihomo::proxy::probe_source().unwrap().unwrap().0;
            probe
                .eval("document.querySelector('footer button:last-child').click()")
                .unwrap();
            wait(
                &main,
                "document.querySelectorAll('dialog.routing .options button').length >= 3",
            );
            main.eval("document.querySelectorAll('dialog.routing .options button')[1].click()")
                .unwrap();
            wait(
                &main,
                "document.querySelector('dialog.routing .actions button:last-child:not(:disabled)')",
            );
            main.eval(
                "document.querySelector('dialog.routing .actions button:last-child').click()",
            )
            .unwrap();
            wait(&main, "!document.querySelector('dialog.routing')");
            assert_ne!(before, mihomo::proxy::probe_source().unwrap().unwrap().0);
            action(format!("verify {port}"));
            main.eval("document.querySelector('.probe-entry').click()")
                .unwrap();
            let next = wait_window(&handle, "probe");
            wait(&next, "document.querySelector('.pick small')");
            next.eval("document.querySelector('.pick small').closest('button').click()")
                .unwrap();
            wait(
                &next,
                "document.querySelectorAll('.line').length === 1 && document.querySelector('.exit.local') && document.querySelector('.probe-meter')?.innerText.includes('100%')",
            );
            next.eval("document.querySelector('.line button').click()")
                .unwrap();
            wait(
                &next,
                "document.querySelector('dl')?.innerText.toLowerCase().includes('process') && document.querySelector('dl')?.innerText.includes('DIRECT')",
            );
            println!(
                "保存分流后，同一目标新连接直达本地端口，32 KiB，进程规则命中 DIRECT，旧实例流量未混入"
            );
        }));
        drop(child.stdin.take());
        let _ = child.wait();
        handle.exit(0);
        result
    });
    app.run_return(|_, _| {});
    mihomo::shutdown();
    crate::journal::shutdown();
    test.join().unwrap().unwrap();
}
