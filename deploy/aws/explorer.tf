# With `explorer = true`, lets a block explorer on any website read this node: the node answers plain HTTP
# to CloudFront only, and CloudFront gives browsers HTTPS and repeats an answer instead of asking again.
locals {
  explorer      = var.explorer ? 1 : 0
  explorer_port = 26680
}

data "aws_ec2_managed_prefix_list" "cloudfront" {
  count = local.explorer
  name  = "com.amazonaws.global.cloudfront.origin-facing"
}

# shortcut: this admits every CloudFront customer, not only us. Check a secret header in the node if someone abuses it.
resource "aws_vpc_security_group_ingress_rule" "explorer" {
  count             = local.explorer
  security_group_id = aws_security_group.node.id
  description       = "Explorer data, read-only, for CloudFront"
  prefix_list_id    = data.aws_ec2_managed_prefix_list.cloudfront[0].id
  ip_protocol       = "tcp"
  from_port         = local.explorer_port
  to_port           = local.explorer_port
}

resource "aws_cloudfront_cache_policy" "explorer" {
  count = local.explorer
  name  = "${var.name}-explorer"
  # The node says no-store. A minimum above zero overrules that, so a crowd costs the signer one answer per block.
  min_ttl     = 4
  default_ttl = 4
  max_ttl     = 4
  parameters_in_cache_key_and_forwarded_to_origin {
    cookies_config {
      cookie_behavior = "none"
    }
    headers_config {
      header_behavior = "none"
    }
    # The options the node knows. Others are dropped, so they cannot be used to get around the cache.
    query_strings_config {
      query_string_behavior = "whitelist"
      query_strings {
        items = ["after", "before", "from", "limit"]
      }
    }
  }
}

# The data is public, so any website may read it.
data "aws_cloudfront_response_headers_policy" "any_site" {
  count = local.explorer
  name  = "Managed-SimpleCORS"
}

resource "aws_cloudfront_distribution" "explorer" {
  count   = local.explorer
  enabled = true
  comment = "Explorer data from ${var.name}"

  origin {
    origin_id   = "node"
    domain_name = aws_eip.node.public_dns
    custom_origin_config {
      http_port              = local.explorer_port
      https_port             = 443
      origin_protocol_policy = "http-only"
      origin_ssl_protocols   = ["TLSv1.2"]
      origin_read_timeout    = 10
    }
  }

  default_cache_behavior {
    target_origin_id           = "node"
    allowed_methods            = ["GET", "HEAD"]
    cached_methods             = ["GET", "HEAD"]
    viewer_protocol_policy     = "https-only"
    cache_policy_id            = aws_cloudfront_cache_policy.explorer[0].id
    response_headers_policy_id = data.aws_cloudfront_response_headers_policy.any_site[0].id
  }

  restrictions {
    geo_restriction {
      restriction_type = "none"
    }
  }
  viewer_certificate {
    cloudfront_default_certificate = true
  }
}
