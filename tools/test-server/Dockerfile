# 手元で完結して試すための sshd（product-baseline §3）。
#
# **本番と同じ系統に合わせています。**実機は OpenSSH 8.7 / 9.9 の RHEL 系でした
# （Issue 002）。AlmaLinux 9 は RHEL 9 系で、OpenSSH 8.7 が載ります。
#
# **ここで再現したいのは「繋がること」ではありません。**
#   - /var/log がログインユーザーで読めないこと（D20 の setfacl を試すため）
#   - ログが UTF-8 とは限らないこと（Issue 002 の文字コード）
#   - tail -f が流れ続けること（Issue 005）
FROM almalinux:9

# glibc-gconv-extra が無いと iconv が EUC-JP を知らない（RHEL 9 は変換表が別）。
# **sudo を入れます**（D48 / Issue #19）。実機で `sudo -n true` が
# 「パスワードが必要です」と返った状態を、手元で作れるようにするためです。
RUN dnf -y install openssh-server acl glibc-langpack-ja glibc-gconv-extra sudo \
    && dnf clean all \
    && ssh-keygen -A

# 実機と同じく、鍵だけで入る
# **パスワード認証を有効にする。**
#
# 置き換える相手（WinSCP / Tera Term）の利用者の多くはこれで繋ぎます（PRD §0-4）。
# **有効にしないと、その経路を通しで確かめられません。**
#
# **使い捨てのコンテナです。**外へは出しません（`up.sh` が 127.0.0.1 に縛る）。
RUN sed -i 's/^#\?PasswordAuthentication.*/PasswordAuthentication yes/' /etc/ssh/sshd_config \
    && sed -i 's/^#\?PubkeyAuthentication.*/PubkeyAuthentication yes/' /etc/ssh/sshd_config \
    && sed -i 's/^#\?PermitRootLogin.*/PermitRootLogin no/' /etc/ssh/sshd_config \
    # テストが並列に走ると既定の 10 を超える。**実際に弾かれた。**
    # PerSourcePenalties（OpenSSH 9.8+）は「認証せずに切った接続」を罰する。
    # sshboard は**ホスト鍵だけ見て、信用できなければ認証せず切る**（D6 の要）ので、
    # その挙動がそのまま罰の対象になり、テストが Disconnected で落ちた。**実際に落ちた。**
    # ここで切るのは手元のテスト用サーバーだけ。**実機では切れない**ので、
    # 製品側は「同じ相手へ何度も探りに行かない」ことで避ける（decisions D24）。
    && printf 'MaxStartups 100:30:200\nMaxSessions 50\nPerSourcePenalties no\n' >> /etc/ssh/sshd_config

# ログインする利用者。**root ではない。**
RUN useradd -m -s /bin/bash probe

# **パスワードでしか入れない利用者。**鍵の経路と混ざらないよう分けます。
# パスワードは試験用の固定文字列で、**製品にも実機にも一切関係しません。**
RUN useradd -m -s /bin/bash pw \
    && echo 'pw:sshboard-test-password' | chpasswd

# **パスワードを聞かれる sudo**（D48 / Issue #19）。
#
# 実機の状態がこれでした ——
#
# ```
# $ sudo -n true
# sudo: パスワードが必要です
# ```
#
# `NOPASSWD` を**付けません。**付けたら、直したい状態が再現しません。
# **`probe` には sudo を与えません** —— `sudoers` の道が閉じている側も要ります。
RUN echo 'pw ALL=(ALL) ALL' > /etc/sudoers.d/pw && chmod 440 /etc/sudoers.d/pw

# --- ここから「再現したい状態」 ---

# 1. root しか読めないログ。実機の /var/log/maillog と同じ状態
RUN printf 'Aug 27 10:00:00 host postfix/smtpd[1]: connect from unknown\n' > /var/log/maillog \
    && chown root:root /var/log/maillog && chmod 600 /var/log/maillog

# 2. EUC-JP のログ。**UTF-8 とは限らない**ことを試すため
RUN printf '設定ファイルの読み込みに失敗しました\nメールの配送キューが滞留しています\n' \
    | iconv -f UTF-8 -t EUC-JP > /var/log/japanese-euc.log \
    && chmod 644 /var/log/japanese-euc.log

# 3. 利用者が読めるアプリのログ。**実務ではここが読めれば足りる場合がある**
RUN mkdir -p /home/probe/app/logs \
    && printf 'Aug 27 10:00:00 app started\nAug 27 10:00:01 listening\n' > /home/probe/app/logs/app.log \
    && chown -R probe:probe /home/probe/app

# 4. ほかの利用者が持ち主で、グループで書けるファイル（サービスの設定によくある形）。
#    人が画面から上書きしたとき、**持ち主とグループが変わらない**ことを試すため。
#    `probe` は `shared` グループの一員として書けますが、持ち主ではありません。
RUN groupadd shared \
    && usermod -aG shared probe \
    && usermod -aG shared pw \
    && install -d -m 775 -o pw -g shared /srv/shared \
    && printf 'owned by the service user\n' > /srv/shared/service.conf \
    && chown pw:shared /srv/shared/service.conf && chmod 664 /srv/shared/service.conf

COPY grow.sh /usr/local/bin/grow.sh
COPY entrypoint.sh /usr/local/bin/entrypoint.sh
RUN chmod +x /usr/local/bin/grow.sh /usr/local/bin/entrypoint.sh

EXPOSE 22
ENTRYPOINT ["/usr/local/bin/entrypoint.sh"]
