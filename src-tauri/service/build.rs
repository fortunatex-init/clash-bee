/// 服务由 SCM 从独立目录启动，不能依赖客户端目录或系统另装的 VC++ 运行库。
fn main() {
    static_vcruntime::metabuild();
}
