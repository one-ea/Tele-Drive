# 安全政策 · Security policy

## 私下报告

请优先在最新源码上确认问题。项目目前没有承诺长期维护的旧版本或固定响应时间。

1. 在 GitHub 仓库的 **Security → Advisories** 下查找 **Report a vulnerability**。仅在该入口可用时提交私密报告。
2. 若入口不可用，可在公开 Issue 中只请求私密联系方式。等维护者确认渠道后再提交细节，切勿在公开 Issue 或 PR 中发送敏感材料。
3. 提供版本或提交号、Windows 版本、受影响功能、预期和实际行为、影响范围，以及使用虚构数据的最小复现。请说明是否启用了加密、挂载或同步删除。

请移除 API 凭据、验证码、登录链接与二维码、口令、密钥、会话、账号及聊天标识、个人路径和真实文件。不要上传仓库数据库、恢复包、内存转储或原始日志。若材料已经公开，请先通过相应服务终止受影响的会话或轮换可更换的凭据，再处理公开副本。

## Private reporting

Check the latest source if possible. The project has no guaranteed servicing period for older builds or fixed response deadline.

Use **Security → Advisories → Report a vulnerability** on the GitHub repository if enabled. Otherwise, open a public issue requesting a private contact channel only. Wait for a confirmed private channel before sharing details.

Include the version or commit, Windows version, affected features, expected and observed behavior, impact and a minimal example with synthetic data. Mention encryption, mounting and sync deletion settings where relevant.

Keep credentials, QR codes, sign-in links, keys, account and chat identifiers, personal paths, session files, databases, recovery packages, dumps and raw logs out of reports. If exposed, revoke affected sessions or rotate replaceable credentials before cleaning up public copies.

## 更新与数据 · Updates and data

独立核对更新公钥。恢复包只记录远端引用；重要内容应有独立备份。 / Verify the update key through a separate trusted channel. Recovery metadata depends on remote access. Maintain an independent content backup.
