#include "hajiku_fcitx.h"

#include <cstring>

#include <fcitx-utils/capabilityflags.h>
#include <fcitx-utils/key.h>
#include <fcitx-utils/log.h>
#include <fcitx-utils/textformatflags.h>
#include <fcitx/candidatelist.h>
#include <fcitx/inputcontext.h>
#include <fcitx/inputpanel.h>
#include <fcitx/statusarea.h>
#include <fcitx/text.h>
#include <fcitx/userinterfacemanager.h>

namespace hajiku {

namespace {

constexpr const char *ConfigFile = "conf/hajiku.conf";

class HajikuCandidate : public fcitx::CandidateWord {
public:
    HajikuCandidate(HajikuIme *ime, int index, const char *text)
        : fcitx::CandidateWord(fcitx::Text(text)), ime_(ime), index_(index) {}
    void select(fcitx::InputContext *ic) const override { ime_->selectCandidate(ic, index_); }

private:
    HajikuIme *ime_;
    int index_;
};

/// fcitx のキー → コアの特殊キー (0: 特殊キーではない)
uint32_t specialKey(fcitx::KeySym sym) {
    switch (sym) {
    case FcitxKey_BackSpace: return HAJIKU_KEY_BACKSPACE;
    case FcitxKey_Delete:
    case FcitxKey_KP_Delete: return HAJIKU_KEY_DELETE;
    case FcitxKey_Return:
    case FcitxKey_KP_Enter: return HAJIKU_KEY_ENTER;
    case FcitxKey_Escape: return HAJIKU_KEY_ESCAPE;
    case FcitxKey_Tab:
    case FcitxKey_ISO_Left_Tab: return HAJIKU_KEY_TAB;
    case FcitxKey_Left:
    case FcitxKey_KP_Left: return HAJIKU_KEY_LEFT;
    case FcitxKey_Right:
    case FcitxKey_KP_Right: return HAJIKU_KEY_RIGHT;
    case FcitxKey_Up:
    case FcitxKey_KP_Up: return HAJIKU_KEY_UP;
    case FcitxKey_Down:
    case FcitxKey_KP_Down: return HAJIKU_KEY_DOWN;
    case FcitxKey_Home:
    case FcitxKey_KP_Home: return HAJIKU_KEY_HOME;
    case FcitxKey_End:
    case FcitxKey_KP_End: return HAJIKU_KEY_END;
    case FcitxKey_Prior:
    case FcitxKey_KP_Prior: return HAJIKU_KEY_PAGE_UP;
    case FcitxKey_Next:
    case FcitxKey_KP_Next: return HAJIKU_KEY_PAGE_DOWN;
    case FcitxKey_F6: return HAJIKU_KEY_F6;
    case FcitxKey_F7: return HAJIKU_KEY_F7;
    case FcitxKey_F8: return HAJIKU_KEY_F8;
    case FcitxKey_F9: return HAJIKU_KEY_F9;
    case FcitxKey_F10: return HAJIKU_KEY_F10;
    case FcitxKey_Henkan_Mode: return HAJIKU_KEY_HENKAN;
    case FcitxKey_Muhenkan: return HAJIKU_KEY_MUHENKAN;
    case FcitxKey_Hiragana_Katakana:
    case FcitxKey_Hiragana:
    case FcitxKey_Katakana: return HAJIKU_KEY_KANA;
    case FcitxKey_Eisu_toggle: return HAJIKU_KEY_EISU;
    case FcitxKey_Zenkaku_Hankaku:
    case FcitxKey_Zenkaku:
    case FcitxKey_Hankaku: return HAJIKU_KEY_ZENKAKU_HANKAKU;
    default: return 0;
    }
}

/// コアの特殊キー → アプリへ送る fcitx のキー (OSK の BS・改行など)
fcitx::KeySym forwardSym(uint32_t key) {
    switch (key) {
    case HAJIKU_KEY_BACKSPACE: return FcitxKey_BackSpace;
    case HAJIKU_KEY_DELETE: return FcitxKey_Delete;
    case HAJIKU_KEY_ENTER: return FcitxKey_Return;
    case HAJIKU_KEY_ESCAPE: return FcitxKey_Escape;
    case HAJIKU_KEY_TAB: return FcitxKey_Tab;
    case HAJIKU_KEY_SPACE: return FcitxKey_space;
    case HAJIKU_KEY_LEFT: return FcitxKey_Left;
    case HAJIKU_KEY_RIGHT: return FcitxKey_Right;
    case HAJIKU_KEY_UP: return FcitxKey_Up;
    case HAJIKU_KEY_DOWN: return FcitxKey_Down;
    case HAJIKU_KEY_HOME: return FcitxKey_Home;
    case HAJIKU_KEY_END: return FcitxKey_End;
    default: return FcitxKey_None;
    }
}

uint32_t modsOf(const fcitx::Key &key) {
    uint32_t m = 0;
    auto s = key.states();
    if (s.test(fcitx::KeyState::Shift)) m |= HAJIKU_MOD_SHIFT;
    if (s.test(fcitx::KeyState::Ctrl)) m |= HAJIKU_MOD_CTRL;
    if (s.test(fcitx::KeyState::Alt)) m |= HAJIKU_MOD_ALT;
    if (s.test(fcitx::KeyState::Super)) m |= HAJIKU_MOD_SUPER;
    return m;
}

} // namespace

HajikuIme::HajikuIme(fcitx::Instance *instance)
    : instance_(instance), factory_([this](fcitx::InputContext &) {
          auto *st = new HajikuState(engine_);
          // 入力欄ごとに、最初は直接入力 (半角/全角・変換・ひらがなキーで日本語に)
          if (*config_.startDirect) {
              hajiku_session_set_input_mode(st->session(), HAJIKU_INPUT_DIRECT);
          }
          return st;
      }) {
    reloadConfig();
    instance_->inputContextManager().registerProperty("hajikuState", &factory_);

    modeAction_.setShortText("あ");
    modeAction_.setLongText("Hajiku: ひらがな / 直接入力");
    modeAction_.connect<fcitx::SimpleAction::Activated>([this](fcitx::InputContext *ic) { toggleInputMode(ic); });
    instance_->userInterfaceManager().registerAction("hajiku-input-mode", &modeAction_);

    // オンスクリーンキーボード: 起動していればつなぐ。後から起動された時のために 2 秒ごとに確かめる
    osk_ = hajiku_osk_link_new();
    connectOsk();
    oskRetry_ = instance_->eventLoop().addTimeEvent(
        CLOCK_MONOTONIC, fcitx::now(CLOCK_MONOTONIC) + 2000000, 100000, [this](fcitx::EventSourceTime *src, uint64_t) {
            if (!oskIo_) {
                connectOsk();
            }
            src->setNextInterval(2000000);
            src->setOneShot();
            return true;
        });
}

void HajikuIme::connectOsk() {
    if (oskIo_) {
        return;
    }
    int fd = hajiku_osk_link_connect(osk_);
    if (fd < 0) {
        return;
    }
    oskIo_ = instance_->eventLoop().addIOEvent(
        fd, fcitx::IOEventFlags{fcitx::IOEventFlag::In, fcitx::IOEventFlag::Err, fcitx::IOEventFlag::Hup},
        [this](fcitx::EventSourceIO *, int, fcitx::IOEventFlags) {
            onOskReadable();
            return true;
        });
    if (auto *ic = focusedIc()) {
        sync(ic);
    }
}

fcitx::InputContext *HajikuIme::focusedIc() {
    auto *ic = instance_->mostRecentInputContext();
    if (ic && ic->hasFocus() && instance_->inputMethod(ic) == "hajiku") {
        return ic;
    }
    return nullptr;
}

void HajikuIme::onOskReadable() {
    auto *ic = focusedIc();
    int n = hajiku_osk_link_dispatch(osk_, ic ? state(ic)->session() : nullptr);
    if (n < 0) {
        // OSK が閉じられた (イベントの中から自分を消さないよう、次の周回で)
        oskDefer_ = instance_->eventLoop().addDeferEvent([this](fcitx::EventSource *) {
            if (hajiku_osk_link_fd(osk_) < 0) {
                oskIo_.reset();
                // OSK を閉じた: 候補ウィンドウに戻す
                if (auto *ic = focusedIc()) {
                    sync(ic);
                }
            }
            return true;
        });
        return;
    }
    if (n > 0) {
        if (ic) {
            sync(ic);
        } else {
            hajiku_osk_link_publish(osk_, nullptr, 0);
        }
    }
}

void HajikuIme::publishOsk(fcitx::InputContext *ic) {
    if (!oskIo_) {
        return;
    }
    bool active = ic && ic->hasFocus() && instance_->inputMethod(ic) == "hajiku";
    hajiku_osk_link_publish(osk_, ic ? state(ic)->session() : nullptr, active);
}

HajikuIme::~HajikuIme() {
    // セッションは先に消える (プロパティ) が、残っていてもエンジンは参照カウントで生き残る
    oskIo_.reset();
    oskRetry_.reset();
    oskDefer_.reset();
    hajiku_osk_link_free(osk_);
    hajiku_engine_free(engine_);
}

void HajikuIme::reloadConfig() {
    fcitx::readAsIni(config_, ConfigFile);
    char *user = hajiku_default_user_dir();
    std::string dict = *config_.dictDir;
    if (dict.empty()) {
        char *d = hajiku_default_dict_dir();
        dict = d;
        hajiku_string_free(d);
    }
    HajikuEngine *old = engine_;
    engine_ = hajiku_engine_new(dict.c_str(), user);
    hajiku_string_free(user);
    if (const char *err = hajiku_engine_error(engine_)) {
        FCITX_WARN() << "Hajiku: 辞書を開けません (かなのまま確定します): " << err;
    }
    // 既存のセッションは古いエンジンを使い続ける (次の入力欄から新しい辞書)
    hajiku_engine_free(old);
}

void HajikuIme::setConfig(const fcitx::RawConfig &config) {
    config_.load(config, true);
    fcitx::safeSaveAsIni(config_, ConfigFile);
    reloadConfig();
}

HajikuState *HajikuIme::state(fcitx::InputContext *ic) { return ic->propertyFor(&factory_); }

void HajikuIme::applyOptions(fcitx::InputContext *ic) {
    auto flags = ic->capabilityFlags();
    bool password = flags.test(fcitx::CapabilityFlag::Password);
    bool sensitive = flags.test(fcitx::CapabilityFlag::Sensitive);
    hajiku_session_set_options(state(ic)->session(), password, password || sensitive || !*config_.learn, *config_.fullwidthSpace,
                               !password);
}

void HajikuIme::activate(const fcitx::InputMethodEntry &, fcitx::InputContextEvent &event) {
    auto *ic = event.inputContext();
    applyOptions(ic);
    // カーソル直前の文字列 (次の語の予測の文脈)
    if (ic->capabilityFlags().test(fcitx::CapabilityFlag::SurroundingText) && ic->surroundingText().isValid()) {
        const auto &st = ic->surroundingText();
        const std::string &text = st.text();
        // cursor は文字数。UTF-8 のバイト位置に直す
        size_t pos = 0;
        for (unsigned int n = 0; pos < text.size() && n < st.cursor(); ++n) {
            unsigned char c = text[pos];
            pos += c < 0x80 ? 1 : c < 0xE0 ? 2 : c < 0xF0 ? 3 : 4;
        }
        hajiku_session_set_context(state(ic)->session(), text.substr(0, std::min(pos, text.size())).c_str());
    }
    ic->statusArea().addAction(fcitx::StatusGroup::InputMethod, &modeAction_);
    updateModeAction(ic);
    connectOsk();
    publishOsk(ic);
}

void HajikuIme::deactivate(const fcitx::InputMethodEntry &entry, fcitx::InputContextEvent &event) {
    reset(entry, event);
}

void HajikuIme::reset(const fcitx::InputMethodEntry &, fcitx::InputContextEvent &event) {
    // フォーカスが外れた・アプリがリセットした: 未確定は確定して終える (Mozc と同じ)
    auto *ic = event.inputContext();
    hajiku_session_focus_out(state(ic)->session());
    sync(ic);
}

void HajikuIme::keyEvent(const fcitx::InputMethodEntry &, fcitx::KeyEvent &event) {
    if (event.isRelease()) {
        return;
    }
    const fcitx::Key &key = event.key();
    if (key.isModifier()) {
        return;
    }
    auto *ic = event.inputContext();
    applyOptions(ic);
    HajikuSession *s = state(ic)->session();
    int mode = hajiku_session_input_mode(s);
    uint32_t mods = modsOf(key);
    int handled = 0;
    if (uint32_t sp = specialKey(key.sym())) {
        handled = hajiku_session_key_special(s, sp, mods);
    } else {
        uint32_t uc = fcitx::Key::keySymToUnicode(key.sym());
        if (uc >= 0x20 && uc != 0x7F) {
            handled = hajiku_session_key_char(s, uc, mods);
        }
    }
    sync(ic);
    if (hajiku_session_input_mode(s) != mode) {
        updateModeAction(ic);
        // カーソルのそばに「Hajiku - あ / A」を少しのあいだ出す
        instance_->showInputMethodInformation(ic);
    }
    if (handled) {
        event.filterAndAccept();
    }
}

void HajikuIme::selectCandidate(fcitx::InputContext *ic, int index) {
    hajiku_session_select_candidate(state(ic)->session(), index);
    sync(ic);
}

void HajikuIme::sync(fcitx::InputContext *ic) {
    HajikuSession *s = state(ic)->session();

    if (char *c = hajiku_session_take_commit(s)) {
        ic->commitString(c);
        hajiku_string_free(c);
    }
    uint32_t fwd[16];
    uint32_t n = hajiku_session_take_forward(s, fwd, 16);
    for (uint32_t i = 0; i < n; ++i) {
        fcitx::KeySym sym = forwardSym(fwd[i]);
        if (sym != FcitxKey_None) {
            ic->forwardKey(fcitx::Key(sym), false);
            ic->forwardKey(fcitx::Key(sym), true);
        }
    }

    auto &panel = ic->inputPanel();
    panel.reset();

    // 未確定: 全体に下線、変換中の候補は強調
    HajikuPreedit info{};
    std::string pre = hajiku_session_preedit(s, &info);
    if (!pre.empty()) {
        fcitx::Text text;
        fcitx::TextFormatFlags base = fcitx::TextFormatFlag::Underline;
        if (info.has_highlight) {
            if (info.hl_start_bytes > 0) text.append(pre.substr(0, info.hl_start_bytes), base);
            text.append(pre.substr(info.hl_start_bytes, info.hl_end_bytes - info.hl_start_bytes),
                        fcitx::TextFormatFlags{fcitx::TextFormatFlag::HighLight, fcitx::TextFormatFlag::Underline});
            if (info.hl_end_bytes < pre.size()) text.append(pre.substr(info.hl_end_bytes), base);
        } else {
            text.append(pre, base);
        }
        text.setCursor(static_cast<int>(info.cursor_bytes));
        if (ic->capabilityFlags().test(fcitx::CapabilityFlag::Preedit)) {
            panel.setClientPreedit(text);
        } else {
            panel.setPreedit(text);
        }
    }

    // 候補 (入力中の候補・変換候補・次の語の予測)
    uint32_t count = hajiku_session_candidate_count(s);
    // 次の語の予測 (未確定なし) は、設定しなければ候補ウィンドウには出さない (OSK の候補バーには出る)
    if (hajiku_session_is_predicting(s) && !*config_.predictNext) {
        count = 0;
    }
    // OSK を出している間は候補を OSK の候補バーにだけ出す
    if (oskIo_ && *config_.candidatesOnOsk) {
        count = 0;
    }
    if (count > 0) {
        int pageSize = static_cast<int>(hajiku_session_page_size(s));
        int selected = hajiku_session_selected(s);
        auto list = std::make_unique<fcitx::CommonCandidateList>();
        list->setPageSize(pageSize);
        list->setLayoutHint(*config_.verticalList ? fcitx::CandidateLayoutHint::Vertical
                                                  : fcitx::CandidateLayoutHint::Horizontal);
        // 数字で選べるのは変換中だけ (それ以外は数字をそのまま入力する)
        if (selected >= 0) {
            list->setSelectionKey(fcitx::Key::keyListFromString("1 2 3 4 5 6 7 8 9"));
        } else {
            list->setSelectionKey(fcitx::KeyList(static_cast<size_t>(pageSize), fcitx::Key()));
        }
        for (uint32_t i = 0; i < count; ++i) {
            const char *t = hajiku_session_candidate(s, i);
            list->append<HajikuCandidate>(this, static_cast<int>(i), t ? t : "");
        }
        if (selected >= 0) {
            list->setPage(selected / pageSize);
            list->setGlobalCursorIndex(selected);
        }
        panel.setCandidateList(std::move(list));
    }

    ic->updatePreedit();
    ic->updateUserInterface(fcitx::UserInterfaceComponent::InputPanel);
    publishOsk(ic);
}

std::string HajikuIme::subModeLabelImpl(const fcitx::InputMethodEntry &, fcitx::InputContext &ic) {
    return hajiku_session_input_mode(state(&ic)->session()) == HAJIKU_INPUT_DIRECT ? "A" : "あ";
}

void HajikuIme::updateModeAction(fcitx::InputContext *ic) {
    bool direct = hajiku_session_input_mode(state(ic)->session()) == HAJIKU_INPUT_DIRECT;
    modeAction_.setShortText(direct ? "A" : "あ");
    modeAction_.update(ic);
    ic->updateUserInterface(fcitx::UserInterfaceComponent::StatusArea);
}

void HajikuIme::toggleInputMode(fcitx::InputContext *ic) {
    HajikuSession *s = state(ic)->session();
    bool direct = hajiku_session_input_mode(s) == HAJIKU_INPUT_DIRECT;
    hajiku_session_set_input_mode(s, direct ? HAJIKU_INPUT_HIRAGANA : HAJIKU_INPUT_DIRECT);
    sync(ic);
    updateModeAction(ic);
    instance_->showInputMethodInformation(ic);
}

} // namespace hajiku

FCITX_ADDON_FACTORY(hajiku::HajikuFactory);
