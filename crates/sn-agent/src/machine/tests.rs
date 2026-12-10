use super::*;

const STAT: &str = "cpu  100 5 40 800 20 1 4 30 0 0\ncpu0 50 2 20 400 10 0 2 15 0 0\ncpu1 50 3 20 400 10 1 2 15 0 0\nintr 1\nctxt 2\n";

const DEV: &str = "Inter-|   Receive                                                |  Transmit
 face |bytes    packets errs drop fifo frame compressed multicast|bytes    packets errs drop fifo colls carrier compressed
    lo: 500 5 0 0 0 0 0 0 500 5 0 0 0 0 0 0
  eth0:1000 10 0 3 2 0 0 0 2000 20 0 0 0 0 0 0
docker0: 70 7 0 0 0 0 0 0 80 8 0 0 0 0 0 0
";

#[test]
fn процессор_делится_на_занятое_и_отобранное() {
    assert_eq!(
        cpu(STAT),
        Some(Cpu {
            busy: 150,
            steal: 30,
            total: 1000
        })
    );
    assert_eq!(cores(STAT), Some(2));
    assert_eq!(cpu("intr 1"), None);
    assert_eq!(cores(""), None);
}

#[test]
fn память_без_кэша() {
    let text = "MemTotal:        8000 kB\nMemFree:          500 kB\nMemAvailable:    6000 kB\nBuffers:          100 kB\nCached:          1000 kB\n";
    assert_eq!(
        memory(text),
        Some(Volume {
            used: 2000 * 1024,
            total: 8000 * 1024
        })
    );
    let old = "MemTotal:        8000 kB\nMemFree:          500 kB\nBuffers:          100 kB\nCached:          1000 kB\n";
    assert_eq!(memory(old).unwrap().used, 6400 * 1024);
    assert_eq!(memory(""), None);
}

#[test]
fn сетевые_счётчики_по_интерфейсам() {
    let links = links(DEV);
    assert_eq!(links.len(), 3);
    assert_eq!(
        links["eth0"],
        Link {
            rx: 1000,
            tx: 2000,
            packets: 10,
            lost: 5
        }
    );
}

#[test]
fn счётчики_ядра_ищутся_по_имени() {
    let text = "TcpExt: SyncookiesSent SyncookiesRecv ListenOverflows ListenDrops\nTcpExt: 7 1 2 9\nIpExt: InNoRoutes\nIpExt: 0\n";
    assert_eq!(counter(text, "TcpExt", "SyncookiesSent"), Some(7));
    assert_eq!(counter(text, "TcpExt", "ListenDrops"), Some(9));
    assert_eq!(counter(text, "TcpExt", "Нет"), None);
    assert_eq!(counter(text, "IpExt", "InNoRoutes"), Some(0));
    assert_eq!(counter("", "TcpExt", "ListenDrops"), None);
    let snmp =
        "Ip: Forwarding DefaultTTL\nIp: 1 64\nTcp: RtoAlgorithm MaxConn CurrEstab\nTcp: 1 -1 42\n";
    assert_eq!(counter(snmp, "Tcp", "CurrEstab"), Some(42));
}

#[test]
fn переполнение_очереди_ядра_складывается_по_ядрам() {
    assert_eq!(
        backlog("0000a1b2 00000010 00000000\n0000ffff 0000000f 00000000\n"),
        31
    );
    assert_eq!(backlog(""), 0);
}

#[test]
fn основной_интерфейс_по_маршруту_по_умолчанию() {
    let route = "Iface\tDestination\tGateway \tFlags\tRefCnt\tUse\tMetric\tMask\t\tMTU\tWindow\tIRTT\nwg0\t0000000A\t00000000\t0001\t0\t0\t0\t000000FF\t0\t0\t0\nvenet0\t00000000\t0100000A\t0003\t0\t0\t0\t00000000\t0\t0\t0\n";
    assert_eq!(default_link(route, ""), Some("venet0".to_string()));
    let six = "00000000000000000000000000000000 00 00000000000000000000000000000000 00 fe800000000000000000000000000001 00000400 00000001 00000000 00000003 ens3\n";
    assert_eq!(default_link("Iface\n", six), Some("ens3".to_string()));
    let none = "00000000000000000000000000000000 00 00000000000000000000000000000000 00 00000000000000000000000000000000 ffffffff 00000001 00000000 00200200 lo\n";
    assert_eq!(default_link("", none), None);
}

#[test]
fn название_системы_короткое() {
    let text = "PRETTY_NAME=\"Ubuntu 24.04.1 LTS\"\nNAME=\"Ubuntu\"\nVERSION_ID=\"24.04\"\n";
    assert_eq!(os_name(text), Some("Ubuntu 24.04".to_string()));
    assert_eq!(
        os_name("PRETTY_NAME='Arch Linux'\nNAME='Arch Linux'\n"),
        Some("Arch Linux".to_string())
    );
    assert_eq!(os_name(""), None);
    assert_eq!(
        os_name(&format!("NAME=\"{}\"\n", "я".repeat(200)))
            .unwrap()
            .chars()
            .count(),
        60
    );
}

#[test]
fn диски_без_повторов_и_загрузочного_раздела() {
    let mounts = "/dev/vda1 / ext4 ro 0 0\n/dev/vda1 /tmp ext4 rw 0 0\nproc /proc proc rw 0 0\n/dev/vda2 /boot ext4 rw 0 0\n/dev/vda15 /boot/efi vfat rw 0 0\n/dev/vdb1 /var/lib\\040data xfs rw 0 0\n/dev/loop1 /snap/core squashfs ro 0 0\n";
    assert_eq!(volumes(mounts), vec!["/", "/var/lib data"]);
    assert_eq!(volumes("overlay / overlay rw 0 0\n"), vec!["/"]);
    assert_eq!(
        fuller(
            Volume { used: 1, total: 2 },
            Volume {
                used: 90,
                total: 100
            }
        ),
        Volume {
            used: 90,
            total: 100
        }
    );
}

struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("sn-agent-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        Folder(path)
    }

    fn put(&self, path: &str, text: &str) {
        let path = self.0.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn считаются_только_настоящие_сетевые_карты() {
    let folder = Folder::new("links");
    folder.put("proc/net/dev", DEV);
    folder.put("proc/stat", STAT);
    folder.put("sys/class/net/eth0/device/vendor", "x");
    let machine = Machine::at(&folder.0);
    let names: Vec<String> = machine.counters().links.into_keys().collect();
    assert_eq!(names, vec!["eth0"]);

    folder.put("sys/class/net/eth0/master/device/vendor", "x");
    folder.put(
        "proc/net/route",
        "Iface\tDestination\tGateway\tFlags\tRefCnt\tUse\tMetric\tMask\ndocker0\t00000000\t0\t3\t0\t0\t0\t00000000\n",
    );
    let names: Vec<String> = machine.counters().links.into_keys().collect();
    assert_eq!(names, vec!["docker0"]);
}

#[test]
fn без_файлов_ядра_пусто_но_не_падает() {
    let folder = Folder::new("empty");
    let machine = Machine::at(&folder.0);
    assert_eq!(machine.counters(), Counters::default());
    assert_eq!(machine.trouble(), Trouble::default());
    assert_eq!(machine.about(), About::default());
    let level = machine.level();
    assert_eq!(level.uptime, None);
    assert_eq!(level.memory, None);
    assert_eq!(level.conntrack, None);
}

#[cfg(target_os = "linux")]
#[test]
fn настоящий_линукс_читается() {
    let machine = Machine::default();
    let counters = machine.counters();
    assert!(counters.cpu.unwrap().total > 0);
    assert!(machine.about().cores.unwrap() > 0);
    let level = machine.level();
    assert!(level.uptime.unwrap() > 0);
    let memory = level.memory.unwrap();
    assert!(memory.used > 0 && memory.used < memory.total);
    let disk = level.disk.unwrap();
    assert!(disk.used > 0 && disk.used <= disk.total);
}
