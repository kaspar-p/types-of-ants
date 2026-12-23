FROM nginx:1.31.11

# Use NGINX interpolation to turn this file into /etc/nginx/conf.d/default.conf,
# overwriting the previous file there.
COPY nginx.conf /etc/nginx/templates/default.conf.template

# The access log as JSON, for ant-lumberjack.
COPY nginx-main.conf /etc/nginx/nginx.conf

CMD ["nginx", "-g", "daemon off;"]
