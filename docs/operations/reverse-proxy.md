# 反向代理配置

## 本文档回答什么

`cratestack-server` 前面挂 Nginx（或同类 OpenResty、Traefik、Apache）时必须改哪些默认值，为什么默认配置会让大文件上传、分片上传、下载断点续传和 Cargo 拉包出现难以定位的故障，以及一份可直接复制执行的 HTTPS 反代配置示例。

本文档只覆盖反代层。进程本身的部署模式、端口与优雅关闭见 [deployment.md](deployment.md)，Web 管理端的开发代理见 [../../web/README.md](../../web/README.md)。

## 为什么必须调默认值

`cratestack-server` 的核心功能是搬运大文件：crate 制品最大接近 1 GiB、rustup 多卷导出按查询参数 `maxVolumeSizeBytes` 切分、Cargo 多卷导出按导出任务请求体的 `maxVolumeSizeBytes` 切分、分片上传的单片默认 64 MiB（`[chunk_upload] default_chunk_size`）。这两类多卷导出都没有配置项，每次导出显式传参，因此反代层不按固定体积调参，而是要求请求体不被截断。Nginx 的默认值是按「普通网页」设计的，与这条链路冲突的默认项有四个：

| Nginx 默认值 | 后果 | 必须改成 |
| --- | --- | --- |
| `client_max_body_size 1m` | 任何超过 1 MiB 的请求直接 `413 Request Entity Too Large`，且响应体是 Nginx 的 HTML 错误页，不是统一错误模型 | `0`（不限制，由服务端 `server.request_body_limit_bytes` 兜底）或与配置一致的值 |
| `proxy_request_buffering on` | Nginx 先把整个请求体收进磁盘再一次性转发给后端。分片上传的「边传边落盘」收益归零，弱网下进度条停在 100% 但后端仍无响应 | `off` |
| `proxy_read_timeout 60s` | 64 MiB 分片在 10 Mbps 上行需要约 54 秒，叠加慢启动与重传极易超过 60 秒，表现为上传中途 `504 Gateway Time-out` | 不小于 `[chunk_upload] request_timeout_ms`（默认 300000），建议 `600s` |
| `proxy_buffering on` | 下载大文件时 Nginx 把响应缓存到 `proxy_temp`，既占磁盘又让 `Range` 续传的首字节延迟变长 | `off` |

另外两个不是默认值、但同样常见的坑：

- **`proxy_http_version` 默认 1.0**：HTTP/1.0 默认 `Connection: close`，每个分片都要新建 TCP 连接，并发 3 路分片就是 3 次握手加 3 次 TLS 握手。必须显式写 `proxy_http_version 1.1` 并清空 `Connection` 头。
- **`gzip on` 全局生效**：对 `.crate`（已是 gzip 压缩）、`.zip`、`.tar.gz` 再压一遍纯属浪费 CPU，且会让 `Content-Length` 变成 chunked，破坏 `Range` 语义。用 `gzip_types` 白名单排除二进制。

## 必配项清单

| 配置项 | 值 | 作用 |
| --- | --- | --- |
| `client_max_body_size` | `0` | 不在反代层截断请求体 |
| `proxy_request_buffering` | `off` | 请求体流式直传后端 |
| `proxy_buffering` | `off` | 响应流式直传客户端，保 `Range` 与低延迟 |
| `proxy_http_version` | `1.1` | 复用连接，配合分片并发 |
| `proxy_set_header Connection` | `""` | 清空关闭标记，保持长连接 |
| `proxy_read_timeout` | `600s` | 覆盖单片慢上传 |
| `proxy_send_timeout` | `600s` | 覆盖慢客户端下载 |
| `proxy_connect_timeout` | `10s` | 后端不可达时快速失败 |
| `proxy_set_header X-Forwarded-For` | `$proxy_add_x_forwarded_for` | 保留真实客户端 IP |
| `proxy_set_header X-Forwarded-Proto` | `$scheme` | 服务端拼接 `public_base_url` 时取真实协议 |

`X-Request-Id` **不要**在反代层生成。服务端中间件统一注入该头，反代若强行覆盖会丢失前端传入的链路 ID；只想透传就写 `proxy_set_header X-Request-Id $http_x_request_id;`。

## 关键取值依据

- `client_max_body_size` 取 `0` 而不是某个大数：真实上限由 `[server] request_body_limit_bytes`（默认 `8589934592`，即 8 GiB）控制，超出时返回统一错误模型的 `413`，比 Nginx 的 HTML 错误页更利于前端展示。若合规要求反代层也限流，取与 `request_body_limit_bytes` 相同的值。
- `proxy_read_timeout` 取 `600s` 而不是刚好 `300s`：`[chunk_upload] request_timeout_ms` 默认 300000 毫秒，是**服务端处理**预算；反代计时从收到请求头开始，包含网络传输时间，必须留余量。
- `proxy_request_buffering off` 的代价是后端必须自己扛住慢速连接的读超时，这与 `[chunk_upload] request_timeout_ms` 的设计一致；开启 buffering 反而会出现「Nginx 已收完、后端还在等」的双份超时叠加。

## 完整配置示例

下面是最小可用的 HTTPS 反代配置。把 `cratestack.example.com` 换成真实域名。

Web 管理端产物已在编译期内嵌进 `cratestack-server` 二进制（见 [打包与发布](packaging.md)），
后端自己提供 `/`、`/assets/**` 与单页应用回退，因此反代只需把**所有**请求转发到后端，
不再需要 `root` 指向 `web/dist`，也不需要在 Nginx 里写 `try_files`。

~~~nginx
upstream cratestack_backend {
    server 127.0.0.1:8080;
    keepalive 32;
}

# 管理端静态资源 + API 反代。Web 与 API 必须同源，否则会触发跨域。
server {
    listen 443 ssl;
    http2 on;
    server_name cratestack.example.com;

    ssl_certificate     /etc/nginx/certs/cratestack.crt;
    ssl_certificate_key /etc/nginx/certs/cratestack.key;

    # 大文件上传不在反代层截断
    client_max_body_size 0;
    client_body_timeout  600s;

    # 二进制制品不压缩，保 Content-Length 与 Range 语义
    gzip on;
    gzip_types text/plain text/css application/javascript application/json
               application/xml image/svg+xml;
    gzip_min_length 1024;

    # Web 管理端、Swagger UI、全部 API 与 Cargo 协议路径都交给后端
    location / {
        proxy_pass http://cratestack_backend;
        proxy_http_version 1.1;
        proxy_set_header Connection "";
        proxy_set_header Host              $host;
        proxy_set_header X-Real-IP         $remote_addr;
        proxy_set_header X-Forwarded-For   $proxy_add_x_forwarded_for;
        proxy_set_header X-Forwarded-Proto $scheme;

        proxy_request_buffering off;
        proxy_buffering         off;
        proxy_connect_timeout   10s;
        proxy_send_timeout      600s;
        proxy_read_timeout      600s;
    }
}

server {
    listen 80;
    server_name cratestack.example.com;
    return 301 https://$host$request_uri;
}
~~~

Cargo 协议路径 `/api/cargo/{registryCode}/**` 已包含在 `location /` 内，无需单独配置。若要把 Cargo registry 暴露在独立域名（例如 `crates.example.com`），再加一个 `location /` 把请求转发到 `http://cratestack_backend/api/cargo/` 的同款配置即可，四项关键开关必须重复写一遍，`location` 之间不继承。

### 只用后端托管静态资源（推荐）

内嵌模式下前端与接口天然同源：`web/.env.production` 的 `VITE_APP_BASE_API` 是 `/api`，
浏览器请求 `https://cratestack.example.com/api/...` 由后端直接响应，不存在前缀改写，也不需要 Nginx 托管 `web/dist`。
把 `[server] embed_web` 保持默认 `true` 即可。

若要用已有的静态资源服务托管前端（例如统一走 CDN），把 `[server] embed_web` 设为 `false`
（环境变量 `CRATESTACK_SERVER__EMBED_WEB=false`），此时后端只提供 `/api` 与 `/swagger-ui`，根路径回到统一的 JSON 404；
前端改由静态服务器按 `try_files $uri $uri/ /index.html` 回退，但必须保证 `/api/` 与 `/swagger-ui` 反代到后端，
否则接口会拿到 `index.html`，表现为「所有接口都返回 HTML」。

`location /swagger-ui` 必须带尾斜杠访问（`/swagger-ui/`）：Swagger UI 首页用相对路径引用
`swagger-ui.css`、`swagger-ui-bundle.js` 等资源，去掉尾斜杠会让这些资源解析到站点根目录而 404。
Web 管理端的「系统 → 接口文档」页已按带尾斜杠的地址内嵌，无需额外处理。

### rustup 客户端

`/api/rustup/dist/**` 与 `/api/rustup/update/**` 已包含在 `location /` 内，反代层不需要额外 `location`。
客户端侧只需把两个环境变量指向本站，取值与拼装规则见 [rustup-client.md](rustup-client.md)：

~~~bash
export RUSTUP_DIST_SERVER='https://cratestack.example.com/api/rustup'
export RUSTUP_UPDATE_ROOT='https://cratestack.example.com/api/rustup/update'
~~~

这两个前缀必须与 `[proxy.rustup] client_dist_server` 或 `server.public_base_url` 推导出的下载前缀一致；
若反代改写了 `/api` 前缀（例如挂到子路径），清单里改写出的包地址会与客户端实际可达的地址不符，
此时用 `client_dist_server` 显式指定对外前缀。

## 上传与下载链路校验

配置完成后按顺序验证，任何一步不符就回到上表核对：

~~~bash
# 1. 反代层不再截断：应返回服务端响应，而不是 Nginx 的 413
curl -sS -o /dev/null -w '%{http_code}\n' \
  -X POST -H 'Content-Type: application/octet-stream' \
  --data-binary @/dev/null 'https://cratestack.example.com/api/chunk-uploads'

# 2. Range 可用：应返回 206 且带 Content-Range
curl -sS -D- -o /dev/null -H 'Range: bytes=0-1023' \
  'https://cratestack.example.com/api/openapi.json'

# 3. 文档可达：确认反代没有拦到子路径
curl -sS 'https://cratestack.example.com/api/openapi.json' | head -c 200
~~~

第 2 步若返回 `200` 且无 `Content-Range`，说明 `proxy_buffering on` 或 `gzip` 把 `Range` 吃掉了。

## 常见故障对照

| 现象 | 根因 | 处置 |
| --- | --- | --- |
| 上传超过 1 MiB 立刻失败，响应是 HTML | `client_max_body_size` 仍是默认 `1m` | 改为 `0` |
| 分片上传进度走完但服务端一直 pending | `proxy_request_buffering on`，后端其实还没收到 | 改 `off` |
| 单片上传中途 `504` | `proxy_read_timeout` 小于单片传输耗时 | 调至 `600s` |
| 下载断点续传拿不到 `206` | `gzip` 压了二进制或 `proxy_buffering on` | 用 `gzip_types` 白名单加 `proxy_buffering off` |
| 并发分片整体很慢 | `proxy_http_version` 默认 1.0，每片新建连接 | 写 `1.1` 且 `Connection ""` |
| 服务端日志 `request_id` 全是同一个 | 反代层覆盖了 `X-Request-Id` | 删除反代侧生成，只透传 `$http_x_request_id` |
| 前端刷新后 404 | 关闭了 `[server] embed_web` 且静态服务器缺 `/index.html` 回退 | 保持 `embed_web = true`，或补 `$uri $uri/ /index.html` |
| 首页正常但接口全部返回 HTML | 静态服务器把 `/api/` 也做了单页应用回退 | 把 `/api/` 与 `/swagger-ui` 反代到后端 |
