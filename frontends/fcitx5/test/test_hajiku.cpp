// fcitx5 の testfrontend を使って、アドオンを実際の fcitx5 のインスタンスに読み込んで動かす。
// 使い方は tests.sh (FCITX_ADDON_DIRS / XDG_DATA_DIRS を用意してから起動する)
#include <cstdio>
#include <memory>
#include <sys/socket.h>
#include <sys/un.h>
#include <unistd.h>
#include <fcntl.h>
#include <cstdlib>
#include <string>

#include <fcitx-module/testfrontend/testfrontend_public.h>
#include <fcitx-utils/event.h>
#include <fcitx-utils/key.h>
#include <fcitx/addonmanager.h>
#include <fcitx/candidatelist.h>
#include <fcitx/inputcontextmanager.h>
#include <fcitx/inputmethodgroup.h>
#include <fcitx/inputmethodmanager.h>
#include <fcitx/inputpanel.h>
#include <fcitx/instance.h>

using namespace fcitx;

static int failures = 0;

#define CHECK(cond)                                                                                                    \
    do {                                                                                                               \
        if (!(cond)) {                                                                                                 \
            std::fprintf(stderr, "FAIL %s:%d: %s\n", __FILE__, __LINE__, #cond);                                       \
            ++failures;                                                                                                \
        }                                                                                                              \
    } while (0)

static std::string preeditOf(InputContext *ic) {
    auto &p = ic->inputPanel();
    auto s = p.clientPreedit().toString();
    return s.empty() ? p.preedit().toString() : s;
}

static void type(AddonInstance *tf, ICUUID uuid, const std::string &keys) {
    for (char c : keys) {
        Key k(c == ' ' ? std::string("space") : std::string(1, c));
        tf->call<ITestFrontend::keyEvent>(uuid, k, false);
        tf->call<ITestFrontend::keyEvent>(uuid, k, true);
    }
}

static void press(AddonInstance *tf, ICUUID uuid, const char *key) {
    tf->call<ITestFrontend::keyEvent>(uuid, Key(key), false);
    tf->call<ITestFrontend::keyEvent>(uuid, Key(key), true);
}

static void dumpCandidates(InputContext *ic) {
    auto list = ic->inputPanel().candidateList();
    if (!list) {
        std::printf("  (候補なし)\n");
        return;
    }
    std::printf("  候補(%d):", list->size());
    for (int i = 0; i < list->size() && i < 9; ++i) {
        std::printf(" %s%s", i == list->cursorIndex() ? "*" : "", list->candidate(i).text().toString().c_str());
    }
    std::printf("\n");
}

// グループが Hajiku だけ: 最初は直接入力、変換キーで日本語、無変換で戻る
static void scenarioSingle(Instance *instance) {
    auto *tf = instance->addonManager().addon("testfrontend");
    auto uuid = tf->call<ITestFrontend::createInputContext>("single");
    auto *ic = instance->inputContextManager().findByUUID(uuid);
    ic->focusIn();
    instance->setCurrentInputMethod(ic, "hajiku", false);
    bool sent = tf->call<ITestFrontend::sendKeyEvent>(uuid, Key("a"), false);
    CHECK(!sent); // 直接入力: アプリへ
    sent = tf->call<ITestFrontend::sendKeyEvent>(uuid, Key("Henkan_Mode"), false);
    CHECK(sent);
    type(tf, uuid, "k");
    CHECK(preeditOf(ic) == "ｋ"); // 綴りの途中は全角で表示
    type(tf, uuid, "a");
    CHECK(preeditOf(ic) == "か");
    tf->call<ITestFrontend::pushCommitExpectation>("か");
    press(tf, uuid, "Muhenkan");
    CHECK(preeditOf(ic).empty());
    sent = tf->call<ITestFrontend::sendKeyEvent>(uuid, Key("a"), false);
    CHECK(!sent);
    // 半角/全角 で日本語へ (グループが1つなら fcitx のトリガーにならず Hajiku に届く)
    sent = tf->call<ITestFrontend::sendKeyEvent>(uuid, Key("Zenkaku_Hankaku"), false);
    CHECK(sent);
    type(tf, uuid, "a");
    CHECK(preeditOf(ic) == "あ");
    press(tf, uuid, "Escape");
    tf->call<ITestFrontend::destroyInputContext>(uuid);
    std::printf("単独グループ: OK\n");
}

static void scenario(Instance *instance) {
    auto *tf = instance->addonManager().addon("testfrontend");
    CHECK(tf != nullptr);
    if (!tf) return;
    auto uuid = tf->call<ITestFrontend::createInputContext>("testapp");
    auto *ic = instance->inputContextManager().findByUUID(uuid);
    CHECK(ic != nullptr);
    ic->focusIn();
    instance->setCurrentInputMethod(ic, "hajiku", false);
    CHECK(instance->inputMethod(ic) == "hajiku");
    std::printf("現在の入力メソッド: %s\n", instance->inputMethod(ic).c_str());
    // ほかの入力メソッドと並べていても最初は直接入力
    CHECK(!tf->call<ITestFrontend::sendKeyEvent>(uuid, Key("a"), false));
    press(tf, uuid, "Henkan_Mode");

    // 1. 文変換して確定
    tf->call<ITestFrontend::pushCommitExpectation>("今日はいい天気");
    type(tf, uuid, "kyouhaiitenki");
    std::printf("未確定: %s\n", preeditOf(ic).c_str());
    CHECK(preeditOf(ic) == "きょうはいいてんき");
    dumpCandidates(ic);
    press(tf, uuid, "space");
    std::printf("変換: %s\n", preeditOf(ic).c_str());
    dumpCandidates(ic);
    press(tf, uuid, "Return");
    CHECK(preeditOf(ic).empty());
    // 次の語の予測は既定で出さない
    CHECK(!ic->inputPanel().candidateList());

    // 2. 先頭の文節だけ確定 → 残りを変換
    tf->call<ITestFrontend::pushCommitExpectation>("一人で");
    tf->call<ITestFrontend::pushCommitExpectation>("帰る");
    type(tf, uuid, "hitoridekaeru");
    press(tf, uuid, "space");
    press(tf, uuid, "space"); // 2 番目 = 先頭文節「一人で」
    std::printf("文節: %s\n", preeditOf(ic).c_str());
    press(tf, uuid, "Return");
    std::printf("残り: %s\n", preeditOf(ic).c_str());
    CHECK(preeditOf(ic) == "かえる");
    press(tf, uuid, "space");
    dumpCandidates(ic);
    // 変換中の数字キーで候補を選ぶ: 帰る は何番目か探す
    auto list = ic->inputPanel().candidateList();
    int idx = -1;
    for (int i = 0; list && i < list->size() && i < 9; ++i) {
        if (list->candidate(i).text().toString() == "帰る") idx = i;
    }
    CHECK(idx >= 0);
    if (idx >= 0) press(tf, uuid, std::to_string(idx + 1).c_str());
    CHECK(preeditOf(ic).empty());

    // 3. F7 でカタカナ、Esc で取り消し、BS
    tf->call<ITestFrontend::pushCommitExpectation>("テスト");
    type(tf, uuid, "tesuto");
    press(tf, uuid, "F7");
    CHECK(preeditOf(ic) == "テスト");
    press(tf, uuid, "Return");
    type(tf, uuid, "abc");
    press(tf, uuid, "Escape");
    press(tf, uuid, "Escape");
    CHECK(preeditOf(ic).empty());

    // 4. 未確定が無い時の Ctrl+C / Enter はアプリへ
    bool sent = tf->call<ITestFrontend::sendKeyEvent>(uuid, Key("Control+c"), false);
    CHECK(!sent);
    sent = tf->call<ITestFrontend::sendKeyEvent>(uuid, Key("Return"), false);
    CHECK(!sent);

    // 5. 候補をクリック (CandidateWord::select)
    tf->call<ITestFrontend::pushCommitExpectation>("猫");
    type(tf, uuid, "neko");
    list = ic->inputPanel().candidateList();
    CHECK(list && list->size() > 0);
    if (list) list->candidate(0).select(ic);
    CHECK(preeditOf(ic).empty());

    // 6. 未確定のままフォーカスを外す → 確定される
    tf->call<ITestFrontend::pushCommitExpectation>("かな");
    type(tf, uuid, "kana");
    ic->focusOut();
    CHECK(preeditOf(ic).empty());

    tf->call<ITestFrontend::destroyInputContext>(uuid);
}

// 偽のオンスクリーンキーボード: ソケットで待ち受けて、アドオンにタップ・フリックを送る
static int oskListen = -1;
static int oskConn = -1;

static void oskSend(const char *json) {
    std::string line = std::string(json) + "\n";
    (void)!write(oskConn, line.data(), line.size());
}

static std::string oskReadAll() {
    std::string out;
    char buf[65536];
    for (;;) {
        ssize_t n = read(oskConn, buf, sizeof buf);
        if (n <= 0) break;
        out.append(buf, n);
    }
    return out;
}

static ICUUID oskIc;

static void scenarioOskStart(Instance *instance) {
    const char *path = std::getenv("HAJIKU_OSK_SOCKET");
    CHECK(path != nullptr);
    if (!path) return;
    unlink(path);
    oskListen = socket(AF_UNIX, SOCK_STREAM, 0);
    sockaddr_un addr{};
    addr.sun_family = AF_UNIX;
    std::snprintf(addr.sun_path, sizeof addr.sun_path, "%s", path);
    CHECK(bind(oskListen, reinterpret_cast<sockaddr *>(&addr), sizeof addr) == 0);
    listen(oskListen, 4);

    auto *tf = instance->addonManager().addon("testfrontend");
    oskIc = tf->call<ITestFrontend::createInputContext>("osk");
    auto *ic = instance->inputContextManager().findByUUID(oskIc);
    ic->focusIn(); // activate でアドオンがつないでくる
    instance->setCurrentInputMethod(ic, "hajiku", false);
    oskConn = accept(oskListen, nullptr, nullptr);
    CHECK(oskConn >= 0);
    fcntl(oskConn, F_SETFL, O_NONBLOCK);
    // かな配列: 8 = あ、9 = か、5 = 改行 (keys.rs の並び)
    tf->call<ITestFrontend::pushCommitExpectation>("いく");
    oskSend(R"({"t":"hello"})");
    oskSend(R"({"t":"tap","mode":0,"idx":8})");
    oskSend(R"({"t":"tap","mode":0,"idx":8})");
    oskSend(R"({"t":"flick","mode":0,"idx":9,"dir":2})");
}

static void scenarioOskCheck(Instance *instance) {
    auto *ic = instance->inputContextManager().findByUUID(oskIc);
    std::printf("OSK からの入力の未確定: %s\n", preeditOf(ic).c_str());
    CHECK(preeditOf(ic) == "いく");
    // OSK がつながっている間は候補ウィンドウを出さない
    CHECK(!ic->inputPanel().candidateList());
    std::string got = oskReadAll();
    // 状態 (候補つき) が送り返されている
    CHECK(got.find("\"active\":true") != std::string::npos);
    CHECK(got.find("行く") != std::string::npos);
    std::printf("OSK へ送られた状態: %zu バイト\n", got.size());
    oskSend(R"({"t":"tap","mode":0,"idx":5})");
}

static void scenarioOskDone(Instance *instance) {
    auto *ic = instance->inputContextManager().findByUUID(oskIc);
    CHECK(preeditOf(ic).empty());
    close(oskConn);
    close(oskListen);
    std::printf("OSK: OK\n");
}

int main() {
    char arg0[] = "test_hajiku";
    char arg1[] = "--disable=all";
    char arg2[] = "--enable=testfrontend,testui,testim,hajiku";
    char *argv[] = {arg0, arg1, arg2};
    Instance instance(3, argv);
    instance.addonManager().registerDefaultLoader(nullptr);
    std::unique_ptr<EventSource> defer;
    std::unique_ptr<EventSourceTime> check, done;
    defer = instance.eventLoop().addDeferEvent([&instance, &check, &done](EventSource *) {
        auto &imm = instance.inputMethodManager();
        auto group = imm.currentGroup();
        group.inputMethodList().clear();
        group.inputMethodList().emplace_back("hajiku");
        group.setDefaultInputMethod("");
        imm.setGroup(group);
        scenarioSingle(&instance);
        // キーボードと並べて使う
        group.inputMethodList().clear();
        group.inputMethodList().emplace_back("testim");
        group.inputMethodList().emplace_back("hajiku");
        imm.setGroup(group);
        scenario(&instance);
        scenarioOskStart(&instance);
        // OSK のメッセージはイベントループで届くので、時間をおいて確かめる (ここから数える)
        auto t0 = now(CLOCK_MONOTONIC);
        check = instance.eventLoop().addTimeEvent(CLOCK_MONOTONIC, t0 + 1000000, 0, [&instance](EventSourceTime *, uint64_t) {
            scenarioOskCheck(&instance);
            return true;
        });
        done = instance.eventLoop().addTimeEvent(CLOCK_MONOTONIC, t0 + 2000000, 0, [&instance](EventSourceTime *, uint64_t) {
            scenarioOskDone(&instance);
            instance.exit();
            return true;
        });
        return true;
    });
    instance.exec();
    std::printf(failures ? "FAILED (%d)\n" : "OK\n", failures);
    return failures ? 1 : 0;
}
