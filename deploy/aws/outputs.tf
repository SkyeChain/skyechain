output "address" {
  description = "What players type before the # and the join code."
  value       = aws_eip.node.public_ip
}

output "repository" {
  description = "Where to push the image."
  value       = aws_ecr_repository.node.repository_url
}

output "logs" {
  description = "Shows the join code and every block."
  value       = "aws logs tail ${aws_cloudwatch_log_group.node.name} --follow --region ${var.region}"
}

output "explorer" {
  description = "Where a block explorer reads this node, if explorer is on."
  value       = var.explorer ? "https://${aws_cloudfront_distribution.explorer[0].domain_name}" : null
}
